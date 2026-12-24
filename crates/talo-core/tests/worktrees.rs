//! HU #7: what git says of the worktrees while it is asked again and again, with real repositories.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use talo_core::worktrees::{changes, look};
use tempfile::{TempDir, tempdir};

fn git(folder: &Path, args: &[&str]) {
    let output = Command::new("git")
        .args(["-c", "user.name=Talo", "-c", "user.email=talo@example.com"])
        .args(["-c", "commit.gpgsign=false"])
        .args(args)
        .current_dir(folder)
        .output()
        .unwrap();
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "git {args:?}: {error}");
}

fn repository(path: &Path) {
    fs::create_dir_all(path).unwrap();
    git(path, &["init", "-q", "-b", "main"]);
    fs::write(path.join("a.txt"), "a").unwrap();
    fs::write(path.join("b.txt"), "b").unwrap();
    git(path, &["add", "."]);
    git(path, &["commit", "-q", "-m", "first"]);
}

fn place() -> (TempDir, PathBuf) {
    let dir = tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    (dir, root)
}

#[tokio::test]
async fn ca4_counts_what_changed_and_what_is_not_tracked() {
    let (_dir, root) = place();
    let api = root.join("api");
    repository(&api);
    assert_eq!(changes(&api).await.unwrap(), 0);
    fs::write(api.join("a.txt"), "other").unwrap();
    fs::write(api.join("with space.txt"), "new").unwrap();
    fs::create_dir(api.join("new")).unwrap();
    fs::write(api.join("new/one.txt"), "new").unwrap();
    assert_eq!(changes(&api).await.unwrap(), 3);
    // A file with another name is one, not two.
    git(&api, &["mv", "b.txt", "c.txt"]);
    assert_eq!(changes(&api).await.unwrap(), 4);
    // It is no number when git does not answer.
    assert!(changes(&root).await.is_err());
    assert!(changes(&root.join("gone")).await.is_err());
}

#[tokio::test]
async fn ca4_counting_leaves_the_index_of_an_agent_alone() {
    let (_dir, root) = place();
    let api = root.join("api");
    repository(&api);
    let index = || fs::read(api.join(".git/index")).unwrap();
    let before = index();
    // Git would write down that it is the same file, taking the index's lock.
    std::thread::sleep(std::time::Duration::from_millis(1100));
    fs::write(api.join("a.txt"), "a").unwrap();
    assert_eq!(changes(&api).await.unwrap(), 0);
    assert_eq!(index(), before);
    // And someone else's lock is no obstacle.
    fs::write(api.join(".git/index.lock"), "").unwrap();
    assert_eq!(changes(&api).await.unwrap(), 0);
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn ca6_at_most_four_are_asked_at_the_same_time() {
    use std::os::unix::fs::PermissionsExt;

    let (_dir, root) = place();
    let log = root.join("log");
    let hook = root.join("hook");
    // Git runs it to know what changed, and waits for it.
    let script = format!(
        "#!/bin/sh\necho start >> '{0}'\nsleep 0.5\necho end >> '{0}'\nexit 1\n",
        log.display()
    );
    fs::write(&hook, script).unwrap();
    fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();
    let mut asked = Vec::new();
    for name in 0..6 {
        let folder = root.join(name.to_string());
        repository(&folder);
        git(
            &folder,
            &["config", "core.fsmonitor", hook.to_str().unwrap()],
        );
        asked.push(tokio::spawn(async move { changes(&folder).await.unwrap() }));
    }
    for asked in asked {
        assert_eq!(asked.await.unwrap(), 0);
    }
    let log = fs::read_to_string(log).unwrap();
    let mut running = 0;
    let mut most = 0;
    for line in log.lines() {
        running += if line == "start" { 1 } else { -1 };
        most = most.max(running);
    }
    assert!(
        log.lines().filter(|line| *line == "start").count() >= 6,
        "{log}"
    );
    assert_eq!(most, 4, "{log}");
    // The turns are given back.
    assert_eq!(look(&root.join("0")).await.unwrap().len(), 1);
}
