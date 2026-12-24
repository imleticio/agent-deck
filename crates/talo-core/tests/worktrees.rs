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

/// What a repository says to run is not run just because its project is on screen.
#[cfg(unix)]
#[tokio::test]
async fn looking_runs_no_program_that_the_repository_says() {
    use std::os::unix::fs::PermissionsExt;

    let (_dir, root) = place();
    let (api, lib) = (root.join("api"), root.join("lib"));
    repository(&api);
    repository(&lib);
    let lib = lib.to_str().unwrap();
    let file = "protocol.file.allow=always";
    git(&api, &["-c", file, "submodule", "add", "-q", lib, "lib"]);
    fs::write(api.join(".gitattributes"), "* diff=own\n").unwrap();
    git(&api, &["add", "."]);
    git(&api, &["commit", "-q", "-m", "lib"]);

    let hooks = root.join("hooks");
    fs::create_dir(&hooks).unwrap();
    let ran = root.join("ran");
    let program = |name: &str| {
        let path = hooks.join(name);
        let script = format!("#!/bin/sh\necho {name} >> '{}'\nexit 1\n", ran.display());
        fs::write(&path, script).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        path.to_str().unwrap().to_owned()
    };
    program("post-index-change");
    program("reference-transaction");
    for folder in [&api, &api.join("lib")] {
        git(
            folder,
            &["config", "core.hooksPath", hooks.to_str().unwrap()],
        );
        for key in [
            "core.pager",
            "core.editor",
            "core.sshCommand",
            "credential.helper",
            "diff.external",
            "diff.own.textconv",
            "diff.own.command",
            // Last: from here on git runs it.
            "core.fsmonitor",
        ] {
            git(folder, &["config", key, &program(key)]);
        }
    }
    fs::write(api.join("a.txt"), "other").unwrap();
    fs::write(api.join("lib/a.txt"), "other").unwrap();
    git(&api, &["mv", "b.txt", "c.txt"]);
    let _ = fs::remove_file(&ran);

    assert_eq!(look(&api).await.unwrap().len(), 1);
    let files = changes(&api).await.unwrap();
    assert_eq!(fs::read_to_string(&ran).unwrap_or_default(), "");
    // What is changed inside a submodule is its own.
    assert_eq!(files, 2);
    assert_eq!(changes(&api.join("lib")).await.unwrap(), 1);
    assert_eq!(fs::read_to_string(&ran).unwrap_or_default(), "");
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn ca6_at_most_four_are_asked_at_the_same_time() {
    use std::os::unix::fs::PermissionsExt;

    let (_dir, root) = place();
    let log = root.join("log");
    let filter = root.join("filter");
    // Git runs it to know if a file is the same, and waits for it.
    let script = format!(
        "#!/bin/sh\necho start >> '{0}'\nsleep 0.5\necho end >> '{0}'\ncat\n",
        log.display()
    );
    fs::write(&filter, script).unwrap();
    fs::set_permissions(&filter, fs::Permissions::from_mode(0o755)).unwrap();
    let mut asked = Vec::new();
    for name in 0..6 {
        let folder = root.join(name.to_string());
        repository(&folder);
        let filter = filter.to_str().unwrap();
        git(&folder, &["config", "filter.slow.clean", filter]);
        fs::write(folder.join(".git/info/attributes"), "a.txt filter=slow\n").unwrap();
        fs::write(folder.join("a.txt"), "a").unwrap();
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
