//! S11: the branches of a folder and creating one, with a real repository and its origin in the disk.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use talo_core::git::{git_new_branch, git_switch_branch};
use talo_core::worktrees::branches;
use tempfile::{TempDir, tempdir};

fn git(folder: &Path, date: u32, args: &[&str]) -> String {
    let output = Command::new("git")
        .args(["-c", "user.name=Talo", "-c", "user.email=talo@example.com"])
        .args(["-c", "commit.gpgsign=false"])
        .args(args)
        .env("GIT_COMMITTER_DATE", format!("2026-01-{date:02}T10:00:00Z"))
        .current_dir(folder)
        .output()
        .unwrap();
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "git {args:?}: {error}");
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

/// `api`, on `main`, with `old`, `docs` in a worktree, and `far` and `main` in its origin.
fn place() -> (TempDir, PathBuf) {
    let dir = tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let api = root.join("api");
    git(&root, 1, &["init", "-q", "--bare", "-b", "main", "origin.git"]);
    git(&root, 1, &["init", "-q", "-b", "main", "api"]);
    git(&api, 1, &["commit", "-q", "--allow-empty", "-m", "first"]);
    git(&api, 1, &["branch", "old"]);
    git(&api, 1, &["remote", "add", "origin", "../origin.git"]);
    git(&api, 2, &["switch", "-q", "-c", "far"]);
    fs::write(api.join("far.txt"), "far").unwrap();
    git(&api, 2, &["add", "."]);
    git(&api, 2, &["commit", "-q", "-m", "far"]);
    git(&api, 2, &["switch", "-q", "main"]);
    git(&api, 2, &["push", "-q", "origin", "far", "main"]);
    git(&api, 2, &["remote", "set-head", "origin", "main"]);
    git(&api, 2, &["branch", "-q", "-D", "far"]);
    git(&api, 3, &["worktree", "add", "-q", "../docs", "-b", "docs"]);
    git(&root.join("docs"), 3, &["commit", "-q", "--allow-empty", "-m", "docs"]);
    git(&api, 4, &["commit", "-q", "--allow-empty", "-m", "last"]);
    (dir, root)
}

#[tokio::test]
async fn s11_lists_those_here_the_last_ones_first_and_the_rest_of_origin() {
    let (_dir, root) = place();
    let list = branches(&root.join("api")).await.unwrap();
    let local: Vec<_> = list.local.iter().map(|it| (it.name.as_str(), it.checkout.clone())).collect();
    let expected =
        [("main", Some(root.join("api"))), ("docs", Some(root.join("docs"))), ("old", None)];
    assert_eq!(local, expected);
    assert_eq!(list.origin, ["far"]);
    assert!(branches(&root).await.is_err());
}

#[tokio::test]
async fn s11_a_new_branch_is_of_the_folder_or_follows_the_one_of_origin() {
    let (_dir, root) = place();
    let api = root.join("api");
    let path = || api.to_str().unwrap().to_owned();
    fs::write(api.join("notes.txt"), "mine").unwrap();
    let new = git_new_branch(path(), "feat/one".into(), false).await.unwrap();
    assert_eq!(new.branch.as_deref(), Some("feat/one"));
    assert_eq!(fs::read_to_string(api.join("notes.txt")).unwrap(), "mine");
    let far = git_new_branch(path(), "far".into(), true).await.unwrap();
    assert_eq!(far.branch.as_deref(), Some("far"));
    assert_eq!(git(&api, 5, &["rev-parse", "--abbrev-ref", "far@{upstream}"]), "origin/far");
    for name in ["a b", "-f", "--discard-changes", "", "main", "..", "@{-1}"] {
        assert!(git_new_branch(path(), name.into(), false).await.is_err(), "{name:?}");
    }
    assert!(git_new_branch(path(), "nowhere".into(), true).await.is_err());
    assert_eq!(git(&api, 5, &["branch", "--show-current"]), "far");

    // What would be lost stays, and git says why.
    git_switch_branch(path(), "main".into()).await.unwrap();
    git(&api, 5, &["branch", "-q", "-D", "far"]);
    fs::write(api.join("far.txt"), "mine too").unwrap();
    let error = git_new_branch(path(), "far".into(), true).await.err().unwrap();
    assert!(error.contains("far.txt"), "{error}");
    assert_eq!(fs::read_to_string(api.join("far.txt")).unwrap(), "mine too");
    assert_eq!(git(&api, 5, &["branch", "--show-current"]), "main");
}

#[tokio::test]
async fn s11_an_ignored_file_that_the_other_branch_has_is_not_lost() {
    let (_dir, root) = place();
    let api = root.join("api");
    let path = || api.to_str().unwrap().to_owned();
    fs::write(api.join(".gitignore"), "far.txt\n").unwrap();
    fs::write(api.join("far.txt"), "secret").unwrap();
    let new = git_new_branch(path(), "far".into(), true).await.err().unwrap();
    git(&api, 5, &["branch", "-q", "far", "origin/far"]);
    let switch = git_switch_branch(path(), "far".into()).await.err().unwrap();
    for error in [new, switch] {
        assert!(error.contains("far.txt"), "{error}");
    }
    assert_eq!(fs::read_to_string(api.join("far.txt")).unwrap(), "secret");
}

#[tokio::test]
async fn s11_a_tag_with_the_name_of_a_branch_does_not_change_it() {
    let (_dir, root) = place();
    let api = root.join("api");
    let path = || api.to_str().unwrap().to_owned();
    git(&api, 5, &["tag", "old", "main"]);
    let old = git_switch_branch(path(), "old".into()).await.unwrap();
    assert_eq!(old.branch.as_deref(), Some("old"));
}
