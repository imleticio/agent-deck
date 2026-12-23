//! Where commands are looked for (HU #37 CA3 and CA4). An app opened from Finder gets a short
//! `PATH`, without Homebrew or `~/.local/bin`, so the user's login shell is asked for its own, once.
//!
//! Until [`look_up`] is called, commands use the `PATH` of this process, as under `cargo run`. From
//! then on every command of this crate waits for the answer and gets it as its `PATH`: the process
//! environment is not changed, since other threads may be reading it.

use std::ffi::{OsStr, OsString};
use std::io::Read;
use std::os::unix::ffi::OsStringExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

/// How long the shell may take; then it is ended, with all it started.
pub const LIMIT: Duration = Duration::from_secs(5);

/// More than any `PATH`: a shell that writes without end is not kept in memory.
const MAX_PATH: usize = 1 << 20;

enum State {
    /// Nobody asked for another one.
    Inherited,
    Looking,
    Found(OsString),
}

static STATE: Mutex<State> = Mutex::new(State::Inherited);
static FOUND: Condvar = Condvar::new();
/// The one [`look_up`] asks.
static SHELL: Running = Mutex::new(None);

/// The shell being asked, until it is waited for: after that, its number may be another process's.
type Running = Mutex<Option<u32>>;

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Asks the user's shell for its `PATH`, on its own thread. Only the first call does it.
pub fn look_up() {
    let shell = std::env::var_os("SHELL").filter(|shell| !shell.is_empty());
    look_up_in(shell.unwrap_or_else(|| "/bin/zsh".into()), LIMIT);
}

/// [`look_up`] in another `shell` and with another `limit`, for tests.
pub fn look_up_in(shell: OsString, limit: Duration) {
    /// Whatever happens to the thread, nobody is left waiting.
    struct Answer;
    impl Answer {
        fn give(&self, path: Option<OsString>) {
            let mut state = lock(&STATE);
            if matches!(*state, State::Looking) {
                let received = std::env::var_os("PATH").unwrap_or_default();
                *state = State::Found(
                    path.unwrap_or_else(|| fallback(&received, dirs::home_dir().as_deref())),
                );
                FOUND.notify_all();
            }
        }
    }
    impl Drop for Answer {
        fn drop(&mut self) {
            self.give(None);
        }
    }

    {
        let mut state = lock(&STATE);
        if !matches!(*state, State::Inherited) {
            return;
        }
        *state = State::Looking;
    }
    let answer = Answer;
    // If it cannot start, the closure is dropped, and `answer` with it.
    let _ = std::thread::Builder::new()
        .name("search-path".into())
        .spawn(move || ask_as(&SHELL, &shell, limit, |path| answer.give(path)));
}

/// `received` and, after it, the folders where commands usually are, without repeating any.
pub fn fallback(received: &OsStr, home: Option<&Path>) -> OsString {
    let mut folders: Vec<PathBuf> = std::env::split_paths(received)
        .filter(|folder| !folder.as_os_str().is_empty())
        .collect();
    let usual = ["/opt/homebrew/bin", "/usr/local/bin"].map(PathBuf::from);
    for folder in usual
        .into_iter()
        .chain(home.map(|home| home.join(".local/bin")))
    {
        if !folders.contains(&folder) {
            folders.push(folder);
        }
    }
    // Only a folder with a `:` cannot be joined, and that is one of the home.
    std::env::join_paths(folders).unwrap_or_else(|_| received.to_owned())
}

/// Runs `shell` as a login and interactive one, as a new terminal does, and gives `found` its
/// `PATH` as soon as it is known; `None` if it fails or `limit` passes. Returns once the shell has
/// ended, by itself or because the limit passed. Blocking.
pub fn ask(shell: &OsStr, limit: Duration, found: impl FnOnce(Option<OsString>)) {
    ask_as(&Running::default(), shell, limit, found);
}

fn ask_as(running: &Running, shell: &OsStr, limit: Duration, found: impl FnOnce(Option<OsString>)) {
    let deadline = Instant::now() + limit;
    let mark = uuid::Uuid::new_v4().simple().to_string();
    let Ok(mut child) = start(running, shell, &mark) else {
        return found(None);
    };
    found(
        child
            .stdout
            .take()
            .and_then(|output| read(output, &mark, deadline)),
    );
    while Instant::now() < deadline {
        {
            let mut running = lock(running);
            // `None`: it was ended by `stop`.
            if running.is_none() || !matches!(child.try_wait(), Ok(None)) {
                *running = None;
                break;
            }
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    // Not waited for yet if the limit passed, even if only something it started is left.
    end(running);
    let _ = child.wait();
}

fn start(running: &Running, shell: &OsStr, mark: &str) -> std::io::Result<Child> {
    // Every shell reads this the same way, and it does not depend on the PATH it ends up with.
    // What its configuration writes is outside the marks.
    let script =
        format!("/usr/bin/printf %s {mark}; /usr/bin/printenv PATH; /usr/bin/printf %s {mark}");
    let mut name = OsString::from("-");
    name.push(Path::new(shell).file_name().unwrap_or(shell));
    let mut command = Command::new(shell);
    command
        // A `-` before the name is a login shell in all of them; `-l` is not.
        .arg0(name)
        .args(["-i", "-c", &script])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    if let Some(home) = dirs::home_dir().filter(|home| home.is_dir()) {
        command.current_dir(home);
    }
    // SAFETY: `setsid` is async-signal-safe. In a session of its own the shell cannot touch the
    // terminal this process may have, and all it starts can be found by it.
    unsafe {
        command.pre_exec(|| {
            if libc::setsid() == -1 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let mut running = lock(running);
    let child = command.spawn()?;
    *running = Some(child.id());
    Ok(child)
}

/// What `output` has between two `mark`s. It does not wait for its end: something the shell left
/// running may keep it open.
fn read(mut output: impl Read + Send + 'static, mark: &str, deadline: Instant) -> Option<OsString> {
    let (sender, chunks) = mpsc::sync_channel::<Vec<u8>>(4);
    std::thread::Builder::new()
        .name("search-path-output".into())
        .spawn(move || {
            let mut chunk = [0; 8192];
            while let Ok(length @ 1..) = output.read(&mut chunk) {
                if sender.send(chunk[..length].to_vec()).is_err() {
                    break;
                }
            }
        })
        .ok()?;
    let mark = mark.as_bytes();
    let find = |text: &[u8]| text.windows(mark.len()).position(|part| part == mark);
    let mut text = Vec::new();
    let mut opened = false;
    loop {
        // Checked too: output without end always has a chunk ready.
        let left = deadline.checked_duration_since(Instant::now())?;
        match chunks.recv_timeout(left) {
            Ok(chunk) => text.extend(chunk),
            Err(RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected) => return None,
        }
        if !opened {
            match find(&text) {
                Some(at) => {
                    text.drain(..at + mark.len());
                    opened = true;
                }
                // The mark may be cut between two chunks.
                None => {
                    text.drain(..text.len().saturating_sub(mark.len()));
                }
            }
        }
        if opened {
            if let Some(end) = find(&text) {
                text.truncate(end);
                if text.last() == Some(&b'\n') {
                    text.pop();
                }
                return (!text.is_empty()).then(|| OsString::from_vec(text));
            }
            if text.len() > MAX_PATH {
                return None;
            }
        }
    }
}

/// Ends the shell that [`look_up`] still asks, for when the app exits: a slow configuration does
/// not outlive it.
pub fn stop() {
    end(&SHELL);
}

/// Ends the shell, unless it has ended, and all it started.
fn end(running: &Running) {
    // Locked until the end, so it is not waited for meanwhile.
    let mut running = lock(running);
    let Some(shell) = running.take() else {
        return;
    };
    let shell = shell.cast_signed();
    // SAFETY: plain calls with numbers. The shell has not been waited for, so it is still its own.
    unsafe { libc::killpg(shell, libc::SIGKILL) };
    // What is in another process group (job control) is still in its session. Something may start
    // while the rest is killed.
    for _ in 0..5 {
        let left: Vec<i32> = processes()
            .into_iter()
            .filter(|&pid| pid != shell && unsafe { libc::getsid(pid) } == shell)
            .collect();
        if left.is_empty() {
            break;
        }
        for pid in left {
            unsafe { libc::kill(pid, libc::SIGKILL) };
        }
    }
}

fn processes() -> Vec<i32> {
    let output = Command::new("/bin/ps")
        .args(["-axo", "pid="])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output();
    output.map_or_else(
        |_| Vec::new(),
        |output| {
            String::from_utf8_lossy(&output.stdout)
                .split_whitespace()
                .filter_map(|pid| pid.parse().ok())
                .collect()
        },
    )
}

/// The `PATH` for a command, once it is known; `None`: that of this process. Blocking.
fn wait() -> Option<OsString> {
    let state = FOUND
        .wait_while(lock(&STATE), |state| matches!(state, State::Looking))
        .unwrap_or_else(PoisonError::into_inner);
    match &*state {
        State::Found(path) => Some(path.clone()),
        _ => None,
    }
}

/// A command that is looked for, and runs, with the right `PATH`. It may block until it is known.
pub(crate) fn blocking_command(program: impl AsRef<OsStr>) -> Command {
    let mut command = Command::new(program);
    if let Some(path) = wait() {
        command.env("PATH", path);
    }
    command
}

/// [`blocking_command`] without blocking: it waits until the `PATH` is known. A time limit of the
/// command starts after this.
pub(crate) async fn command(program: impl AsRef<OsStr>) -> tokio::process::Command {
    let looking = matches!(*lock(&STATE), State::Looking);
    if looking {
        let _ = tokio::task::spawn_blocking(wait).await;
    }
    blocking_command(program).into()
}
