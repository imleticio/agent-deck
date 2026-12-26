//! S11 (performance) headless: 10 MB of output through the same path the
//! window uses (PTY reader → OutputQueue → Session), and an idle session
//! that wakes nobody and changes no row.

use std::path::PathBuf;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use talo_terminal::pty::{OUTPUT_BUDGET, OutputQueue, PtyEvent};
use talo_terminal::session::Session;

const SH: &str = "/usr/bin/env";
const SH_ARGS: &[&str] = &["PS1=$ ", "BASH_SILENCE_DEPRECATION_WARNING=1", "/bin/sh"];

/// A session whose output goes to an [`OutputQueue`]; `wakes` gets one
/// `()` per wake-up the app would receive as a message.
fn start(program: &str, args: &[&str], cols: u16, rows: u16) -> (Session, OutputQueue, mpsc::Receiver<()>) {
    let queue = OutputQueue::default();
    let (tx, wakes) = mpsc::channel();
    let q = queue.clone();
    let session = Session::start(program, args, cols, rows, move |event| {
        if q.push(event) {
            let _ = tx.send(());
        }
    });
    (session, queue, wakes)
}

/// What the app does on one wake-up message: drain batches of
/// [`OUTPUT_BUDGET`] (each one an update of its own) until the queue is
/// empty. Returns whether the shell closed, and the slowest update.
fn on_wake(session: &mut Session, queue: &OutputQueue) -> (bool, Duration) {
    let mut slowest = Duration::ZERO;
    loop {
        let started = Instant::now();
        let batch = queue.take(OUTPUT_BUDGET);
        if !batch.bytes.is_empty() {
            session.on_output(&batch.bytes);
        }
        slowest = slowest.max(started.elapsed());
        if batch.closed.is_some() {
            return (true, slowest);
        }
        if !batch.more {
            return (false, slowest);
        }
    }
}

/// A scratch dir in the system temp dir, removed on drop.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Scratch {
        let dir = std::env::temp_dir().join(format!("terminal-render-perf-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        Scratch(dir)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// CI-safe bound for the whole 10 MB (debug build included); the window
/// target is 3 s, see NOTAS.md for the measured numbers.
const CAT_BUDGET: Duration = Duration::from_secs(3);
/// No single update may block the UI thread longer than this.
const UPDATE_BUDGET: Duration = Duration::from_millis(50);

#[test]
fn s11_cat_of_10_mb_finishes_within_budget_without_long_updates() {
    let scratch = Scratch::new();
    let big = scratch.0.join("big.txt");
    // The issue's exact file: 10 MB of random bytes in base64.
    let made = std::process::Command::new("/bin/sh")
        .arg("-c")
        .arg(format!("head -c 10000000 /dev/urandom | base64 > '{}'", big.display()))
        .status()
        .unwrap();
    assert!(made.success());
    // macOS `base64` does not wrap: one 13.3 MB line, so the screen ends
    // with its last `len % 120` chars (the line soft-wraps at 120 columns).
    let text = std::fs::read_to_string(&big).unwrap();
    let text = text.trim_end();
    let tail = match text.len() % 120 {
        0 => 120,
        n => n,
    };
    let last_line = text[text.len() - tail..].to_string();

    let started = Instant::now();
    let (mut session, queue, wakes) = start("/bin/cat", &[big.to_str().unwrap()], 120, 40);
    let (mut slowest, mut updates) = (Duration::ZERO, 0usize);
    loop {
        wakes.recv_timeout(Duration::from_secs(30)).expect("cat stalled");
        let (closed, slow) = on_wake(&mut session, &queue);
        slowest = slowest.max(slow);
        updates += 1;
        if closed {
            break;
        }
    }
    let elapsed = started.elapsed();
    eprintln!("S11: 10 MB cat in {elapsed:?}, {updates} wake-ups, slowest update {slowest:?}");

    // Everything reached the screen: the file's tail is the last row.
    let grid = session.grid();
    let last_row = (0..40).rev().map(|y| grid.row_text(y)).find(|t| !t.is_empty());
    assert_eq!(last_row.as_deref(), Some(last_line.as_str()));
    assert!(elapsed < CAT_BUDGET, "10 MB cat took {elapsed:?}");
    assert!(slowest < UPDATE_BUDGET, "an update blocked the UI for {slowest:?}");
}

#[test]
fn s11_idle_session_wakes_nobody_and_changes_no_row() {
    let (mut session, queue, wakes) = start(SH, SH_ARGS, 80, 24);
    let end = Instant::now() + Duration::from_secs(5);
    while session.grid().row_text(0) != "$" {
        let left = end.saturating_duration_since(Instant::now());
        wakes.recv_timeout(left).expect("no prompt");
        on_wake(&mut session, &queue);
    }
    // Let any late prompt output arrive, then watch the idle shell.
    while wakes.recv_timeout(Duration::from_millis(200)).is_ok() {
        on_wake(&mut session, &queue);
    }
    let versions: Vec<u64> = session.grid().rows.iter().map(|r| r.version).collect();

    assert!(
        wakes.recv_timeout(Duration::from_secs(1)).is_err(),
        "an idle shell must not wake the UI"
    );
    // A sync with no new output re-reads no row.
    session.on_output(b"");
    let after: Vec<u64> = session.grid().rows.iter().map(|r| r.version).collect();
    assert_eq!(after, versions, "no row may be re-read while idle");
}

#[test]
fn s11_queue_wakes_once_until_drained() {
    let queue = OutputQueue::default();
    assert!(queue.push(PtyEvent::Output(b"a".to_vec())), "first output wakes");
    assert!(!queue.push(PtyEvent::Output(b"b".to_vec())), "a pending wake covers it");
    let batch = queue.take(OUTPUT_BUDGET);
    assert_eq!((batch.bytes, batch.more, batch.closed), (b"ab".to_vec(), false, None));
    assert!(queue.push(PtyEvent::Output(b"c".to_vec())), "drained: the next output wakes again");
}

#[test]
fn s11_queue_takes_at_most_the_budget_and_closes_after_the_bytes() {
    let queue = OutputQueue::default();
    assert!(queue.push(PtyEvent::Output(b"12345".to_vec())));
    assert!(!queue.push(PtyEvent::Closed(0)));
    let first = queue.take(3);
    assert_eq!((first.bytes, first.more, first.closed), (b"123".to_vec(), true, None));
    let second = queue.take(3);
    assert_eq!((second.bytes, second.more, second.closed), (b"45".to_vec(), false, Some(0)));
}
