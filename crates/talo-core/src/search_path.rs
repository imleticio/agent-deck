//! Where commands are looked for (HU #37 CA3 and CA4). An app opened from Finder gets a short
//! `PATH`, without Homebrew or `~/.local/bin`, so the user's login shell is asked for its own, once.
//!
//! Until [`look_up`] is called, commands use the `PATH` of this process, as under `cargo run`. From
//! then on every command of this crate waits for the answer and gets it as its `PATH`: the process
//! environment is not changed, since other threads may be reading it.

use std::ffi::{CString, OsStr, OsString};
use std::fs::File;
use std::io::Read;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use self::shell::Shell;

mod shell;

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
static SHELL: Running = Mutex::new(Asked::NotYet);

type Running = Mutex<Asked>;

#[derive(Default)]
enum Asked {
    #[default]
    NotYet,
    /// Not waited for yet: after that, its number may be another process's.
    Running(libc::pid_t),
    /// Or stopped before it started, and then it does not start.
    Ended,
}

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
    impl Drop for Answer {
        fn drop(&mut self) {
            answer(None);
        }
    }

    {
        let mut state = lock(&STATE);
        if !matches!(*state, State::Inherited) {
            return;
        }
        *state = State::Looking;
    }
    let last = Answer;
    // If it cannot start, the closure is dropped, and `last` with it.
    let _ = std::thread::Builder::new()
        .name("search-path".into())
        .spawn(move || {
            let _last = last;
            ask_as(&SHELL, &shell, limit, answer);
        });
}

/// Gives the `PATH`, or the usual folders, to all that waits for it. Only the first one counts.
fn answer(path: Option<OsString>) {
    let mut state = lock(&STATE);
    if matches!(*state, State::Looking) {
        let received = std::env::var_os("PATH").unwrap_or_default();
        *state =
            State::Found(path.unwrap_or_else(|| fallback(&received, dirs::home_dir().as_deref())));
        FOUND.notify_all();
    }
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
    let Ok((mut child, output)) = start(running, shell, &mark) else {
        return found(None);
    };
    found(read(output, &mark, deadline));
    while Instant::now() < deadline {
        {
            let mut running = lock(running);
            // Otherwise it was ended by `stop`.
            if !matches!(*running, Asked::Running(_)) || child.ended() {
                *running = Asked::Ended;
                break;
            }
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    // Not waited for yet if the limit passed, even if only something it started is left.
    end(running);
    child.wait();
}

fn start(running: &Running, shell: &OsStr, mark: &str) -> std::io::Result<(Shell, File)> {
    // Every shell reads this the same way, and it does not depend on the PATH it ends up with.
    // What its configuration writes is outside the marks.
    let script =
        format!("/usr/bin/printf %s {mark}; /usr/bin/printenv PATH; /usr/bin/printf %s {mark}");
    // A `-` before the name is a login shell in all of them; `-l` is not.
    let mut name = OsString::from("-");
    name.push(Path::new(shell).file_name().unwrap_or(shell));
    let arguments = [&name, OsStr::new("-i"), OsStr::new("-c"), script.as_ref()];
    let home = dirs::home_dir().filter(|home| home.is_dir());
    let mut running = lock(running);
    if matches!(*running, Asked::Ended) {
        return Err(std::io::ErrorKind::Interrupted.into());
    }
    let started = Shell::start(shell, &arguments, home.as_deref())?;
    *running = Asked::Running(started.0.pid());
    Ok(started)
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

/// For when the app exits: what waits for the `PATH` that [`look_up`] still looks for goes on at
/// once with the usual folders, since the exit waits for it, and the shell is ended.
pub fn stop() {
    // Without a look up there is nothing to stop, and one may come later.
    if matches!(*lock(&STATE), State::Inherited) {
        return;
    }
    answer(None);
    end(&SHELL);
}

/// Ends the shell, unless it has ended, and all it started. If it has not started, it will not.
fn end(running: &Running) {
    // Locked until the end, so it is not waited for meanwhile.
    let mut running = lock(running);
    let Asked::Running(shell) = std::mem::replace(&mut *running, Asked::Ended) else {
        return;
    };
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
    let program = program.as_ref();
    let Some(path) = wait() else {
        return Command::new(program);
    };
    // Looked for here: with a `PATH` of its own and only a name, `Command` forks (see `shell`).
    let mut command = Command::new(find(program, &path));
    command.arg0(program).env("PATH", path);
    command
}

/// The file of `program` in the folders of `path`. If there is none, one that cannot be run, so
/// starting it fails for the same reason as if it had been looked for then.
fn find(program: &OsStr, path: &OsStr) -> PathBuf {
    // An empty folder in the system: what is looked for there is not found.
    const NOWHERE: &str = "/var/empty";
    if program.as_bytes().contains(&b'/') {
        return program.into();
    }
    let mut not_allowed = None;
    // One that is not absolute would depend on where each command runs.
    for folder in std::env::split_paths(path).filter(|folder| folder.is_absolute()) {
        let file = folder.join(program);
        if !file.is_file() {
            continue;
        }
        if runs(&file) {
            return file;
        }
        not_allowed.get_or_insert(file);
    }
    not_allowed.unwrap_or_else(|| Path::new(NOWHERE).join(program))
}

/// The file that `program` is, if there is one that can be run, and the `PATH` it was looked for in. A
/// path that is not whole starts in `folder`, or in the user's.
pub(crate) async fn locate(program: &str, folder: Option<&Path>) -> (Option<PathBuf>, OsString) {
    known().await;
    let path = wait().or_else(|| std::env::var_os("PATH")).unwrap_or_default();
    let folder = folder.map(Path::to_path_buf).or_else(dirs::home_dir).unwrap_or_default();
    let file = folder.join(find(OsStr::new(program), &path));
    (Some(file).filter(|file| file.is_file() && runs(file)), path)
}

/// Whether this user may run `file`.
fn runs(file: &Path) -> bool {
    CString::new(file.as_os_str().as_bytes())
        // SAFETY: a string that ends in a null.
        .is_ok_and(|file| unsafe { libc::access(file.as_ptr(), libc::X_OK) } == 0)
}

/// [`blocking_command`] without blocking: it waits until the `PATH` is known. A time limit of the
/// command starts after this.
pub(crate) async fn command(program: impl AsRef<OsStr>) -> tokio::process::Command {
    known().await;
    blocking_command(program).into()
}

/// [`command`] for a program of macOS, which is also looked for last where macOS has those of an
/// administrator: not every `PATH` has that folder.
pub(crate) async fn system_command(program: &str) -> tokio::process::Command {
    known().await;
    let path = wait().or_else(|| std::env::var_os("PATH")).unwrap_or_default();
    blocking_command(find_in_system(OsStr::new(program), &path)).into()
}

fn find_in_system(program: &OsStr, path: &OsStr) -> PathBuf {
    let folders = std::env::split_paths(path).chain([PathBuf::from("/usr/sbin")]);
    // It cannot fail: they come from a `PATH`.
    let folders = std::env::join_paths(folders).unwrap_or_else(|_| path.to_owned());
    find(program, &folders)
}

/// Waits until the `PATH` is known, without blocking.
async fn known() {
    let looking = matches!(*lock(&STATE), State::Looking);
    if looking {
        let _ = tokio::task::spawn_blocking(wait).await;
    }
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;

    use tempfile::tempdir;

    use super::*;

    fn program(path: &Path, mode: u32) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, "#!/bin/sh\n").unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
    }

    #[test]
    fn ca4_a_shell_stopped_before_it_starts_does_not_start() {
        let running = Running::default();
        end(&running);
        assert!(start(&running, OsStr::new("/bin/sh"), "mark").is_err());
        let mut answers = Vec::new();
        ask_as(&running, OsStr::new("/bin/sh"), LIMIT, |path| {
            answers.push(path);
        });
        assert_eq!(answers, [None]);
    }

    #[test]
    fn ca3_a_command_is_the_first_one_of_the_path_that_can_be_run() {
        let root = tempdir().unwrap();
        let file = |path: &str| root.path().join(path);
        fs::create_dir_all(file("a folder/tool")).unwrap();
        program(&file("not allowed/tool"), 0o644);
        program(&file("one/tool"), 0o755);
        program(&file("two/tool"), 0o755);
        program(&file("not allowed/other"), 0o644);
        let folders = ["a folder", "nothing", "not allowed", "one", "two"].map(file);
        let relative = ["", "."].map(PathBuf::from);
        let path = std::env::join_paths(relative.iter().chain(&folders)).unwrap();
        let find = |name: &str| find(OsStr::new(name), &path);

        assert_eq!(find("tool"), file("one/tool"));
        // One with its folder is not looked for.
        assert_eq!(find("/some/tool"), Path::new("/some/tool"));
        assert_eq!(find("./tool"), Path::new("./tool"));
        // What is left fails as when the system looks for it.
        let error = |name: &str| Command::new(find(name)).status().unwrap_err().kind();
        assert_eq!(error("other"), std::io::ErrorKind::PermissionDenied);
        assert_eq!(error("no-such-tool"), std::io::ErrorKind::NotFound);
    }

    #[test]
    fn s7_a_program_of_macos_is_found_without_its_folder_in_the_path() {
        let root = tempdir().unwrap();
        let lsof = root.path().join("lsof");
        let find = |path: &OsStr| find_in_system(OsStr::new("lsof"), path);
        assert_eq!(find(OsStr::new("")), Path::new("/usr/sbin/lsof"));
        assert_eq!(find(root.path().as_os_str()), Path::new("/usr/sbin/lsof"));
        // The one of the `PATH` goes first.
        program(&lsof, 0o755);
        assert_eq!(find(root.path().as_os_str()), lsof);
    }
}
