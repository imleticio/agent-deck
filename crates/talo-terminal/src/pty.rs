//! The shell process in a PTY (`portable-pty`). Output is read on its own
//! thread and handed to a callback, so the UI thread never blocks on it. Input is written
//! on another one, for the same reason.

use std::ffi::OsString;
use std::io::{self, Read, Write};
use std::path::Path;
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use portable_pty::{Child, CommandBuilder, MasterPty, PtySize, native_pty_system};

use crate::processes;

/// What the reader thread reports.
#[derive(Debug, Clone)]
pub enum PtyEvent {
    /// Bytes the shell wrote.
    Output(Vec<u8>),
    /// The shell exited with this code.
    Closed(u32),
}

/// What a program gets besides the environment of this process.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Environment {
    pub set: Vec<(String, OsString)>,
    /// Variables it does not get.
    pub removed: Vec<String>,
}

/// Bytes the app feeds to the emulator per update (S11). Feeding 1 MiB
/// takes ~1 ms; the grid sync after it ~0.4 ms. Bounded so a flood of
/// output never blocks the UI thread: the window keeps moving and resizing.
pub const OUTPUT_BUDGET: usize = 1 << 20;

/// Hands PTY output from the reader thread to the UI thread (S11).
///
/// macOS PTY reads return ~1 KiB, so a 10 MB `cat` is ~13,000 reads; one
/// message and one grid sync per read took 7.5 s (release). The reader
/// appends here instead and wakes the app only when no wake-up is pending;
/// the app drains up to [`OUTPUT_BUDGET`] per update and syncs once.
#[derive(Clone, Default)]
pub struct OutputQueue(Arc<Mutex<Pending>>);

#[derive(Default)]
struct Pending {
    bytes: Vec<u8>,
    closed: Option<u32>,
    /// A wake-up was sent and the app has not drained the queue yet.
    scheduled: bool,
}

/// What [`OutputQueue::take`] hands to the app.
#[derive(Debug, Default)]
pub struct Batch {
    pub bytes: Vec<u8>,
    /// Bytes remain: the app must take again (no new wake-up comes).
    pub more: bool,
    /// The shell exited with this code, and every byte before that was taken.
    pub closed: Option<u32>,
}

impl OutputQueue {
    /// Queues an event from the reader thread. Returns whether the app
    /// must be woken; `false` while a wake-up is still pending.
    pub fn push(&self, event: PtyEvent) -> bool {
        let mut p = self.0.lock().unwrap();
        match event {
            PtyEvent::Output(bytes) => p.bytes.extend_from_slice(&bytes),
            PtyEvent::Closed(code) => p.closed = Some(code),
        }
        !std::mem::replace(&mut p.scheduled, true)
    }

    /// Takes up to `max` bytes. When nothing remains, the next push wakes
    /// the app again.
    pub fn take(&self, max: usize) -> Batch {
        let mut p = self.0.lock().unwrap();
        let n = p.bytes.len().min(max);
        let bytes = if n == p.bytes.len() {
            std::mem::take(&mut p.bytes)
        } else {
            p.bytes.drain(..n).collect()
        };
        let more = !p.bytes.is_empty();
        if !more {
            p.scheduled = false;
        }
        Batch {
            bytes,
            more,
            closed: p.closed.filter(|_| !more),
        }
    }
}

/// The shell could not be started. Shown on screen as is (S10).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShellError {
    pub shell: String,
    pub reason: String,
}

impl std::fmt::Display for ShellError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Could not start the shell: {}: {}", self.shell, self.reason)
    }
}

pub struct Pty {
    // Dropping the master closes the PTY.
    master: Box<dyn MasterPty + Send>,
    /// To the writer thread, which ends when this is dropped.
    input: mpsc::Sender<Vec<u8>>,
    child: SharedChild,
}

/// The reader thread waits for its end, and dropping the [`Pty`] stops it.
type SharedChild = Arc<Mutex<Box<dyn Child + Send + Sync>>>;

/// Between two looks at whether a shell that closed its terminal ended, which takes it no time.
const EXIT_LOOK: Duration = Duration::from_millis(5);
/// The same while it is being stopped, which may take seconds.
const STOP_LOOK: Duration = Duration::from_millis(20);
/// How long the end of a program that got SIGKILL is waited for.
const LAST_WAIT: Duration = Duration::from_secs(2);

/// The user's shell: `$SHELL`, or `/bin/sh` when it is unset.
pub fn user_shell() -> String {
    std::env::var("SHELL").unwrap_or_else(|_| "/bin/sh".to_string())
}

impl Pty {
    /// Spawns `program args…` in a new PTY of `cols`×`rows`, in `$HOME`,
    /// and starts the reader thread, which calls `on_event` for every chunk
    /// of output and once with [`PtyEvent::Closed`] at the end, when the program exited.
    pub fn spawn(
        program: &str,
        args: &[&str],
        cols: u16,
        rows: u16,
        on_event: impl FnMut(PtyEvent) + Send + 'static,
    ) -> Result<Pty, ShellError> {
        Pty::spawn_in(program, args, None, &Environment::default(), cols, rows, on_event)
    }

    /// [`Pty::spawn`] in the directory `cwd` (`None`: `$HOME`). The caller
    /// checks that `cwd` is a directory: portable-pty silently falls back
    /// to `$HOME` otherwise.
    pub fn spawn_in(
        program: &str,
        args: &[&str],
        cwd: Option<&Path>,
        environment: &Environment,
        cols: u16,
        rows: u16,
        mut on_event: impl FnMut(PtyEvent) + Send + 'static,
    ) -> Result<Pty, ShellError> {
        let fail = |reason: String| ShellError {
            shell: program.to_string(),
            reason,
        };
        // Check a path ourselves so the reason is the OS one
        // ("No such file or directory"); portable-pty wraps it in its own text.
        if program.contains('/')
            && let Err(err) = std::fs::metadata(Path::new(program))
        {
            return Err(fail(os_reason(&err)));
        }

        let pair = native_pty_system()
            .openpty(PtySize {
                rows,
                cols,
                pixel_width: 0,
                pixel_height: 0,
            })
            .map_err(|e| fail(format!("{e:#}")))?;

        let mut cmd = CommandBuilder::new(program);
        cmd.args(args);
        if let Some(cwd) = cwd {
            cmd.cwd(cwd);
        }
        // xterm-ghostty is not in this machine's terminfo database
        // (`infocmp xterm-ghostty` fails outside Ghostty.app), so advertise
        // xterm-256color: its key caps (kcuu1=\EOA with smkx…) match what
        // libghostty-vt's encoder sends in each mode, and it has 256 colors.
        cmd.env("TERM", "xterm-256color");
        for name in &environment.removed {
            cmd.env_remove(name);
        }
        for (name, value) in &environment.set {
            cmd.env(name, value);
        }

        let child = pair.slave.spawn_command(cmd).map_err(|e| fail(format!("{e:#}")))?;
        let child: SharedChild = Arc::new(Mutex::new(child));
        // Only the child keeps the slave open, so reads end when it exits.
        drop(pair.slave);

        let mut reader = pair.master.try_clone_reader().map_err(|e| fail(format!("{e:#}")))?;
        let mut writer = pair.master.take_writer().map_err(|e| fail(format!("{e:#}")))?;

        let ended = child.clone();
        std::thread::Builder::new()
            .name("pty-reader".into())
            .spawn(move || {
                let mut buf = vec![0u8; 64 * 1024];
                loop {
                    match reader.read(&mut buf) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => on_event(PtyEvent::Output(buf[..n].to_vec())),
                    }
                }
                on_event(PtyEvent::Closed(exit_code(&ended)));
            })
            .map_err(|e| fail(os_reason(&e)))?;

        // A write blocks while the program does not read (a long paste into `sleep`), so it
        // cannot be on the UI thread.
        let (input, pending) = mpsc::channel::<Vec<u8>>();
        std::thread::Builder::new()
            .name("pty-writer".into())
            .spawn(move || {
                for bytes in pending {
                    if writer.write_all(&bytes).and_then(|()| writer.flush()).is_err() {
                        break;
                    }
                }
            })
            .map_err(|e| fail(os_reason(&e)))?;

        Ok(Pty {
            master: pair.master,
            input,
            child,
        })
    }

    /// Sets the kernel's window size; the shell gets SIGWINCH (S5).
    pub fn resize(&self, cols: u16, rows: u16, pixel_width: u16, pixel_height: u16) -> io::Result<()> {
        self.master
            .resize(PtySize {
                rows,
                cols,
                pixel_width,
                pixel_height,
            })
            .map_err(|e| io::Error::other(format!("{e:#}")))
    }

    /// The name of the program in front, that the shell started and waits for; `None` when the
    /// shell itself is.
    pub fn program_in_front(&self) -> Option<String> {
        let shell = {
            let mut child = self.child.lock().unwrap();
            if !matches!(child.try_wait(), Ok(None)) {
                return None;
            }
            child.process_id()?
        };
        let group = self.master.process_group_leader()?;
        (u32::try_from(group) != Ok(shell)).then(|| processes::name_of_group(group)).flatten()
    }

    /// What ends the program from another thread.
    pub fn stopper(&self) -> Stopper {
        Stopper(self.child.clone())
    }

    /// Sends bytes to the shell (keyboard input, terminal replies), in order and without waiting
    /// for it to read them. An error means the shell is gone.
    pub fn write(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.input
            .send(bytes.to_vec())
            .map_err(|_| io::ErrorKind::BrokenPipe.into())
    }
}

impl Drop for Pty {
    fn drop(&mut self) {
        let mut child = self.child.lock().unwrap();
        // Once it ended, its pid may be of another process.
        if matches!(child.try_wait(), Ok(None)) {
            let _ = child.kill();
        }
    }
}

/// Ends the program of a terminal and those of its process group (HU #4).
pub struct Stopper(SharedChild);

impl Stopper {
    /// Asks them to end (SIGTERM) and, if the program goes on for `grace`, ends them (SIGKILL).
    /// Returns once it ended, or `LAST_WAIT` after the second: one stuck in the system ends when it
    /// can. Blocking.
    pub fn stop(&self, grace: Duration) {
        let limit = Instant::now() + grace;
        let mut killed = false;
        self.signal(libc::SIGTERM);
        while self.runs() {
            let now = Instant::now();
            if killed && now >= limit + LAST_WAIT {
                return;
            }
            if !killed && now >= limit {
                killed = true;
                self.signal(libc::SIGKILL);
            }
            std::thread::sleep(STOP_LOOK);
        }
    }

    fn runs(&self) -> bool {
        matches!(self.0.lock().unwrap().try_wait(), Ok(None))
    }

    /// The program leads a group with its own number, which is of nobody else while it was not waited
    /// for: the lock is kept meanwhile.
    fn signal(&self, signal: libc::c_int) {
        let mut child = self.0.lock().unwrap();
        if !matches!(child.try_wait(), Ok(None)) {
            return;
        }
        let group = child.process_id().and_then(|id| libc::pid_t::try_from(id).ok());
        if let Some(group) = group.filter(|group| *group > 1) {
            // SAFETY: it only sends a signal.
            unsafe { libc::kill(-group, signal) };
        }
    }
}

/// Waits for the end of `child` without keeping it from whoever stops it.
fn exit_code(child: &SharedChild) -> u32 {
    loop {
        match child.lock().unwrap().try_wait() {
            Ok(Some(status)) => return status.exit_code(),
            Ok(None) => {}
            // Nobody else waits for it, so this does not happen.
            Err(_) => return 1,
        }
        std::thread::sleep(EXIT_LOOK);
    }
}

/// The OS text of an I/O error without Rust's " (os error N)" suffix.
fn os_reason(err: &io::Error) -> String {
    let text = err.to_string();
    match text.rfind(" (os error ") {
        Some(i) => text[..i].to_string(),
        None => text,
    }
}
