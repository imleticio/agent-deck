//! HU #37 CA3 and CA4: asking the user's shell for its `PATH`.

use std::ffi::{OsStr, OsString};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use talo_core::search_path::{LIMIT, ask, fallback};
use tempfile::{TempDir, tempdir};

/// Enough for any shell that works, also on a busy machine.
const LONG: Duration = Duration::from_secs(60);

/// A shell that runs `configuration` and then what it is asked, as `-i -c <script>`.
fn shell(folder: &TempDir, configuration: &str) -> PathBuf {
    program(folder, &format!("{configuration}\neval \"$3\""))
}

fn program(folder: &TempDir, script: &str) -> PathBuf {
    let path = folder.path().join("shell");
    fs::write(&path, format!("#!/bin/sh\n{script}\n")).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    path
}

/// zsh, with `zshrc` as its configuration and not the user's.
fn zsh(folder: &TempDir, zshrc: &str) -> PathBuf {
    fs::write(folder.path().join(".zshrc"), zshrc).unwrap();
    let home = folder.path().display();
    program(
        folder,
        &format!("export ZDOTDIR='{home}'\nexec -a -zsh /bin/zsh \"$@\""),
    )
}

fn path_of(shell: &Path, limit: Duration) -> Option<OsString> {
    let mut path = None;
    ask(shell.as_os_str(), limit, |found| path = found);
    path
}

/// `run` with longer and longer limits, until the shell got to do its part before the limit: macOS
/// may take seconds to start a program it has not seen.
fn with_a_limit<T>(run: impl Fn(Duration) -> Option<T>) -> T {
    [1, 4, 16, 50]
        .into_iter()
        .find_map(|seconds| run(Duration::from_secs(seconds)))
        .expect("the shell starts")
}

fn alive(pid: &str) -> bool {
    let ps = Command::new("/bin/ps")
        .args(["-o", "stat=", "-p", pid])
        .output();
    let state = String::from_utf8(ps.unwrap().stdout).unwrap();
    !state.trim().is_empty() && !state.trim().starts_with('Z')
}

#[test]
fn ca3_the_path_is_read_between_marks_whatever_else_the_shell_writes() {
    let folder = tempdir().unwrap();
    let shell = shell(
        &folder,
        "echo 'PATH=/no/bin'\nprintf 'Last login: ñ \\377'\nprintf 'no end of line'\n\
         export PATH='/one bin:/two'",
    );
    assert_eq!(path_of(&shell, LONG), Some("/one bin:/two".into()));
}

#[test]
fn ca3_a_long_banner_does_not_hide_the_path() {
    let folder = tempdir().unwrap();
    // Longer than one read, and than what a pipe holds.
    let shell = shell(
        &folder,
        "i=0; while [ $i -lt 9000 ]; do printf 'banner '; i=$((i+1)); done; export PATH=/one",
    );
    assert_eq!(path_of(&shell, LONG), Some("/one".into()));
}

#[test]
fn ca3_zsh_reads_the_configuration_of_a_new_terminal() {
    let folder = tempdir().unwrap();
    fs::write(
        folder.path().join(".zprofile"),
        "export PATH=\"/login:$PATH\"",
    )
    .unwrap();
    let shell = zsh(&folder, "echo hello\nexport PATH=\"/interactive:$PATH\"");
    let path = path_of(&shell, LONG).unwrap().into_string().unwrap();
    assert!(path.starts_with("/interactive:/login:"), "{path}");
}

#[test]
fn ca3_bash_answers_too() {
    let folder = tempdir().unwrap();
    fs::write(folder.path().join(".bash_profile"), "export PATH=/login").unwrap();
    let home = folder.path().display();
    let shell = program(
        &folder,
        &format!("export HOME='{home}'\nexec -a -bash /bin/bash \"$@\""),
    );
    assert_eq!(path_of(&shell, LONG), Some("/login".into()));
}

/// What is left running (an `ssh-agent`) keeps the output open, and is not ended.
#[test]
fn ca3_what_the_shell_leaves_running_does_not_delay_the_answer() {
    let folder = tempdir().unwrap();
    let pid = folder.path().join("pid");
    let shell = shell(
        &folder,
        &format!(
            "sleep 300 &\necho $! > '{}'\nexport PATH=/one",
            pid.display()
        ),
    );
    let started = Instant::now();
    assert_eq!(path_of(&shell, LONG), Some("/one".into()));
    assert!(started.elapsed() < LONG);
    let pid = fs::read_to_string(pid).unwrap();
    assert!(alive(pid.trim()));
    Command::new("/bin/kill").arg(pid.trim()).status().unwrap();
}

#[test]
fn ca4_the_limit_is_five_seconds() {
    assert_eq!(LIMIT, Duration::from_secs(5));
}

#[test]
fn ca4_a_slow_shell_is_ended_with_all_it_started() {
    let folder = tempdir().unwrap();
    let pids = folder.path().join("pids");
    // `set -m` gives each one a process group of its own.
    let shell = shell(
        &folder,
        &format!(
            "set -m\nsleep 300 &\necho $! >> '{0}'\n(sleep 301; :) &\necho $! >> '{0}'\n\
             echo $$ >> '{0}'\nsleep 302",
            pids.display()
        ),
    );
    let pids = with_a_limit(|limit| {
        let _ = fs::remove_file(&pids);
        assert_eq!(path_of(&shell, limit), None);
        let pids = fs::read_to_string(&pids).unwrap_or_default();
        (pids.lines().count() == 3).then_some(pids)
    });
    for pid in pids.lines() {
        assert!(!alive(pid), "{pid} is still there");
    }
}

#[test]
fn ca4_a_slow_zshrc_is_ended() {
    let folder = tempdir().unwrap();
    let shell = zsh(&folder, "sleep 60");
    let started = Instant::now();
    assert_eq!(path_of(&shell, Duration::from_secs(1)), None);
    assert!(started.elapsed() < Duration::from_secs(60));
}

/// The answer does not wait for the shell, but the shell does not go on for ever either.
#[test]
fn ca4_a_shell_that_answers_and_does_not_end_is_ended() {
    let folder = tempdir().unwrap();
    let pid = folder.path().join("pid");
    let shell = program(
        &folder,
        &format!(
            "echo $$ > '{}'\nexport PATH=/one\neval \"$3\"\nsleep 60",
            pid.display()
        ),
    );
    let path = with_a_limit(|limit| path_of(&shell, limit));
    assert_eq!(path, "/one");
    assert!(!alive(fs::read_to_string(pid).unwrap().trim()));
}

#[test]
fn ca4_a_shell_that_writes_without_end_is_ended() {
    let folder = tempdir().unwrap();
    let shell = program(&folder, "exec yes");
    assert_eq!(path_of(&shell, Duration::from_secs(1)), None);
}

#[test]
fn ca4_a_broken_shell_gives_no_path_without_waiting_for_the_limit() {
    let folder = tempdir().unwrap();
    let started = Instant::now();
    assert_eq!(path_of(&program(&folder, "exit 1"), LONG), None);
    // It stops before the second mark, and it has no PATH at all.
    assert_eq!(path_of(&program(&folder, "eval \"${3%;*}\""), LONG), None);
    assert_eq!(path_of(&shell(&folder, "unset PATH"), LONG), None);
    assert_eq!(path_of(Path::new("/no/such/shell"), LONG), None);
    assert!(started.elapsed() < LONG);
}

#[test]
fn ca4_the_fallback_is_what_was_received_and_the_usual_folders() {
    let home = Some(Path::new("/Users/me"));
    let path = |received: &str| fallback(OsStr::new(received), home);
    assert_eq!(
        path("/usr/bin:/bin"),
        "/usr/bin:/bin:/opt/homebrew/bin:/usr/local/bin:/Users/me/.local/bin"
    );
    // Those it has stay where they are.
    assert_eq!(
        path("/usr/local/bin:/usr/bin"),
        "/usr/local/bin:/usr/bin:/opt/homebrew/bin:/Users/me/.local/bin"
    );
    assert_eq!(
        path(""),
        "/opt/homebrew/bin:/usr/local/bin:/Users/me/.local/bin"
    );
    assert_eq!(
        fallback(OsStr::new("/bin"), None),
        "/bin:/opt/homebrew/bin:/usr/local/bin"
    );
}
