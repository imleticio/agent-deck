//! S4 (issue #40): what git says that changed in a folder, with real repositories. `origin` is a folder.

use std::ffi::OsStr;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::Command;

use talo_core::diff::{Change, Content, Diff, File, Kind, NO_BASE, Scope, Totals, read, totals};
use tempfile::{TempDir, tempdir};

fn git(folder: &Path, args: &[&str]) {
    let output = Command::new("git")
        .args(["-c", "user.name=Talo", "-c", "user.email=talo@example.com"])
        .args(["-c", "commit.gpgsign=false", "-c", "protocol.file.allow=always"])
        .args(args)
        .current_dir(folder)
        .output()
        .unwrap();
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "git {args:?}: {error}");
}

fn commit(folder: &Path, message: &str) {
    git(folder, &["add", "-A"]);
    git(folder, &["commit", "-q", "--allow-empty", "-m", message]);
}

fn place() -> (TempDir, PathBuf) {
    let dir = tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap().join("api");
    fs::create_dir(&root).unwrap();
    git(&root, &["init", "-q", "-b", "main"]);
    (dir, root)
}

/// A repository with a commit that is also in its `origin`.
fn with_origin() -> (TempDir, PathBuf) {
    let (dir, root) = place();
    fs::write(root.join("a.txt"), "one\ntwo\nthree\n").unwrap();
    commit(&root, "first");
    let origin = dir.path().join("origin.git");
    git(dir.path(), &["clone", "-q", "--bare", "api", "origin.git"]);
    git(&root, &["remote", "add", "origin", origin.to_str().unwrap()]);
    git(&root, &["fetch", "-q", "origin"]);
    (dir, root)
}

fn list(diff: &Diff) -> Vec<String> {
    let line = |file: &File| {
        let letter = file.change.letter();
        format!("{letter} {} +{} -{}", file.path, file.added, file.removed)
    };
    diff.files.iter().map(line).collect()
}

/// The lines of a file, each with its sign and its numbers.
fn lines(file: &File) -> Vec<String> {
    let Content::Hunks(hunks) = &file.content else {
        panic!("{:?}", file.content);
    };
    let number = |it: Option<u32>| it.map(|it| it.to_string()).unwrap_or_default();
    let lines = hunks.iter().flat_map(|hunk| &hunk.lines);
    let line = lines.map(|line| {
        let sign = match line.kind {
            Kind::Same => " ",
            Kind::Added => "+",
            Kind::Removed => "-",
            Kind::NoLineBreak => return "\\".to_owned(),
        };
        format!("{},{}{sign}{}", number(line.old), number(line.new), line.text)
    });
    line.collect()
}

async fn uncommitted(root: &Path) -> Diff {
    read(root.into(), Scope::Uncommitted).await.unwrap()
}

#[tokio::test]
async fn s4_uncommitted_has_the_index_the_rest_and_the_new_files() {
    let (_dir, root) = place();
    fs::create_dir(root.join("src")).unwrap();
    fs::write(root.join("src/main.rs"), "fn main() {\n    old();\n}\n").unwrap();
    fs::write(root.join(".gitignore"), "target\n").unwrap();
    commit(&root, "first");
    fs::write(root.join("src/main.rs"), "fn main() {\n    new();\n    more();\n}\n").unwrap();
    fs::write(root.join("src/new.rs"), "line\n".repeat(10)).unwrap();
    git(&root, &["add", "src/new.rs"]);
    fs::write(root.join("notes.txt"), "note\n").unwrap();
    fs::write(root.join("target"), "built").unwrap();
    // Also from a folder inside.
    for folder in [root.clone(), root.join("src")] {
        let diff = uncommitted(&folder).await;
        assert_eq!(list(&diff), ["A notes.txt +1 -0", "M src/main.rs +2 -1", "A src/new.rs +10 -0"]);
        assert_eq!((diff.branch.as_deref(), diff.base.as_deref()), (Some("main"), None));
        assert_eq!(diff.counts(), (13, 1));
        let shown = lines(&diff.files[1]);
        assert_eq!(shown, ["1,1 fn main() {", "2,-    old();", ",2+    new();", ",3+    more();", "3,4 }"]);
        assert_eq!(lines(&diff.files[0]), [",1+note"]);
    }
}

#[tokio::test]
async fn s4_before_the_first_commit_all_is_added() {
    let (_dir, root) = place();
    fs::write(root.join("a.txt"), "a\n").unwrap();
    fs::write(root.join("b.txt"), "b\n").unwrap();
    git(&root, &["add", "a.txt"]);
    assert_eq!(list(&uncommitted(&root).await), ["A a.txt +1 -0", "A b.txt +1 -0"]);
    assert_eq!(totals(root).await.unwrap(), None);
}

#[tokio::test]
async fn s4_branch_has_its_commits_and_all_has_everything() {
    let (_dir, root) = with_origin();
    git(&root, &["switch", "-q", "-c", "feat/login"]);
    for (name, text) in [("b.txt", "b\n"), ("c.txt", "c\nc\n")] {
        fs::write(root.join(name), text).unwrap();
        commit(&root, name);
    }
    // The base goes on: that is not of the branch.
    git(&root, &["switch", "-q", "main"]);
    fs::write(root.join("of-main.txt"), "x\n").unwrap();
    commit(&root, "main");
    git(&root, &["push", "-q", "origin", "main"]);
    git(&root, &["switch", "-q", "feat/login"]);
    fs::write(root.join("a.txt"), "one\ntwo\n").unwrap();
    fs::write(root.join("new.txt"), "n").unwrap();

    let branch = read(root.clone(), Scope::Branch).await.unwrap();
    assert_eq!(list(&branch), ["A b.txt +1 -0", "A c.txt +2 -0"]);
    assert_eq!(branch.branch.as_deref(), Some("feat/login"));
    assert_eq!(branch.base.as_deref(), Some("origin/main"));
    assert_eq!(list(&uncommitted(&root).await), ["M a.txt +0 -1", "A new.txt +1 -0"]);
    let all = read(root.clone(), Scope::All).await.unwrap();
    assert_eq!(
        list(&all),
        ["M a.txt +0 -1", "A b.txt +1 -0", "A c.txt +2 -0", "A new.txt +1 -0"]
    );
    let expected = Totals { base: "origin/main".into(), added: 4, removed: 1 };
    assert_eq!(totals(root).await.unwrap(), Some(expected));
}

#[tokio::test]
async fn s4_the_base_is_the_default_branch_of_origin() {
    let (_dir, root) = with_origin();
    let base = async |root: &Path| totals(root.into()).await.unwrap().map(|totals| totals.base);
    assert_eq!(base(&root).await.as_deref(), Some("origin/main"));
    git(&root, &["push", "-q", "origin", "main:develop", "main:master"]);
    git(&root, &["fetch", "-q", "origin"]);
    git(&root, &["remote", "set-head", "origin", "develop"]);
    assert_eq!(base(&root).await.as_deref(), Some("origin/develop"));
    git(&root, &["remote", "set-head", "origin", "--delete"]);
    git(&root, &["update-ref", "-d", "refs/remotes/origin/main"]);
    assert_eq!(base(&root).await.as_deref(), Some("origin/master"));
    git(&root, &["remote", "remove", "origin"]);
    assert_eq!(base(&root).await, None);
    for scope in [Scope::Branch, Scope::All] {
        let error = read(root.clone(), scope).await.unwrap_err();
        assert_eq!((error.kind, &*error.message), (NO_BASE, "No base branch found"));
    }
}

#[tokio::test]
async fn s4_names_and_kinds_of_files_that_are_not_usual() {
    let (_dir, root) = place();
    let strange = ["with space.txt", "quo\"te\ttab.txt", "ñandú b/ b.txt", "back\\slash"];
    fs::create_dir(root.join("ñandú b")).unwrap();
    for name in strange {
        fs::write(root.join(name), "a\r\nb\r\n").unwrap();
    }
    let moved = (1..40).map(|line| format!("{line}\n")).collect::<String>();
    fs::write(root.join("before.txt"), &moved).unwrap();
    fs::write(root.join("run.sh"), "run\n").unwrap();
    fs::write(root.join("image.png"), b"a\0b").unwrap();
    fs::write(root.join("will be a link"), "text\n").unwrap();
    fs::write(root.join("again.txt"), "same\n").unwrap();
    fs::write(root.join("again.png"), b"s\0").unwrap();
    commit(&root, "first");
    for name in strange {
        fs::write(root.join(name), "a\r\nc").unwrap();
    }
    git(&root, &["mv", "before.txt", "after wards.txt"]);
    fs::set_permissions(root.join("run.sh"), fs::Permissions::from_mode(0o755)).unwrap();
    fs::write(root.join("image.png"), b"a\0c").unwrap();
    fs::remove_file(root.join("will be a link")).unwrap();
    symlink("run.sh", root.join("will be a link")).unwrap();
    symlink("/nowhere", root.join("link")).unwrap();
    fs::write(root.join("empty"), "").unwrap();
    fs::write(root.join("new.bin"), b"\0").unwrap();
    // Not another content: only written again.
    let index = fs::read(root.join(".git/index")).unwrap();
    for name in ["again.txt", "again.png"] {
        let text = fs::read(root.join(name)).unwrap();
        fs::remove_file(root.join(name)).unwrap();
        fs::write(root.join(name), text).unwrap();
    }

    let diff = uncommitted(&root).await;
    assert_eq!(
        list(&diff),
        [
            "R after wards.txt +0 -0",
            "M back\\slash +1 -1",
            "A empty +0 -0",
            "M image.png +0 -0",
            "A link +1 -0",
            "A new.bin +0 -0",
            "M quo\"te\ttab.txt +1 -1",
            "M run.sh +0 -0",
            "M will be a link +1 -1",
            "M with space.txt +1 -1",
            "M ñandú b/ b.txt +1 -1",
        ]
    );
    let file = |name: &str| diff.files.iter().find(|file| file.path == name).unwrap();
    assert_eq!(file("after wards.txt").old_path.as_deref(), Some("before.txt"));
    assert_eq!(file("after wards.txt").change, Change::Renamed);
    for name in strange {
        assert_eq!(lines(file(name)), ["1,1 a\r", "2,-b\r", ",2+c", "\\"], "{name}");
    }
    assert_eq!(file("image.png").content, Content::Binary);
    assert_eq!(file("new.bin").content, Content::Binary);
    assert_eq!(lines(file("link")), [",1+/nowhere", "\\"]);
    assert_eq!(lines(file("will be a link")), ["1,-text", ",1+run.sh", "\\"]);
    for name in ["run.sh", "empty", "after wards.txt"] {
        assert!(lines(file(name)).is_empty(), "{name}");
    }
    assert_eq!(fs::read(root.join(".git/index")).unwrap(), index, "it is the user's");
}

#[tokio::test]
async fn s4_a_text_or_a_name_that_is_not_utf_8_does_not_hide_the_others() {
    let (_dir, root) = place();
    fs::write(root.join("latin.txt"), b"caf\xe9\n").unwrap();
    commit(&root, "first");
    fs::write(root.join("latin.txt"), b"caf\xe9s\n").unwrap();
    fs::write(root.join("other.txt"), "o\n").unwrap();
    // Not every disk has them.
    let named = fs::write(root.join(OsStr::from_bytes(b"n\xe9.txt")), "n\n").is_ok();
    let diff = uncommitted(&root).await;
    assert_eq!(diff.files.len(), 2 + usize::from(named));
    assert_eq!(lines(&diff.files[0]), ["1,-caf\u{fffd}", ",1+caf\u{fffd}s"]);
}

#[tokio::test]
async fn s4_what_is_too_large_is_only_counted() {
    let (_dir, root) = place();
    fs::write(root.join("known.txt"), "").unwrap();
    commit(&root, "first");
    let line = format!("{}\n", "x".repeat(99));
    for name in ["known.txt", "new.txt"] {
        fs::write(root.join(name), line.repeat(10_001)).unwrap();
    }
    fs::write(root.join("one line.txt"), "y".repeat(3_000_000)).unwrap();
    fs::write(root.join("z.txt"), line.repeat(9_000)).unwrap();
    let diff = uncommitted(&root).await;
    assert_eq!(
        list(&diff),
        ["M known.txt +10001 -0", "A new.txt +10001 -0", "A one line.txt +1 -0", "A z.txt +9000 -0"]
    );
    let large = diff.files.iter().map(|file| file.content == Content::TooLarge);
    assert_eq!(large.collect::<Vec<_>>(), [true, true, true, false]);
    assert_eq!(lines(&diff.files[3]).len(), 9_000);
}

#[tokio::test]
async fn s4_nothing_that_the_repository_says_is_run_or_changes_the_answer() {
    let (dir, root) = place();
    fs::write(root.join("a.txt"), "one\n\ntwo\n").unwrap();
    fs::write(root.join(".gitattributes"), "*.txt diff=mine\n").unwrap();
    commit(&root, "first");
    let mark = dir.path().join("ran");
    let script = dir.path().join("script");
    fs::write(&script, format!("#!/bin/sh\ntouch '{}'\n", mark.display())).unwrap();
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
    let script = script.to_str().unwrap();
    for (key, value) in [
        ("diff.external", script),
        ("diff.mine.textconv", script),
        ("diff.mine.command", script),
        ("core.fsmonitor", script),
        ("core.pager", script),
        ("color.ui", "always"),
        ("diff.noprefix", "true"),
        ("diff.mnemonicPrefix", "true"),
        ("diff.suppressBlankEmpty", "true"),
        ("diff.submodule", "log"),
        ("diff.context", "0"),
    ] {
        git(&root, &["config", key, value]);
    }
    fs::write(root.join("a.txt"), "one\n\nthree\n").unwrap();
    // The setup may have run it.
    let _ = fs::remove_file(&mark);
    let diff = uncommitted(&root).await;
    assert_eq!(lines(&diff.files[0]), ["1,1 one", "2,2 ", "3,-two", ",3+three"]);
    assert!(!mark.exists());
}

#[tokio::test]
async fn s4_conflicts_submodules_and_other_repositories_inside() {
    let (dir, root) = place();
    let library = dir.path().join("library");
    fs::create_dir(&library).unwrap();
    git(&library, &["init", "-q", "-b", "main"]);
    commit(&library, "first");
    git(&root, &["submodule", "--quiet", "add", library.to_str().unwrap(), "library"]);
    fs::write(root.join("a.txt"), "a\n").unwrap();
    fs::write(root.join("deleted.txt"), "a\n").unwrap();
    commit(&root, "first");
    commit(&root.join("library"), "second");
    git(&root, &["switch", "-q", "-c", "other"]);
    for (branch, text) in [("other", "o\n"), ("main", "m\n")] {
        git(&root, &["switch", "-q", branch]);
        fs::write(root.join("a.txt"), text).unwrap();
        git(&root, &["commit", "-q", "-m", branch, "a.txt"]);
    }
    let merge = Command::new("git").args(["merge", "-q", "other"]).current_dir(&root).output();
    assert!(!merge.unwrap().status.success(), "there are conflicts");
    let inside = root.join("nested");
    fs::create_dir(&inside).unwrap();
    git(&inside, &["init", "-q"]);
    fs::write(inside.join("x"), "x").unwrap();
    commit(&inside, "first");

    let diff = uncommitted(&root).await;
    assert_eq!(list(&diff), ["M a.txt +4 -0", "M library +1 -1", "A nested/ +0 -0"]);
    assert_eq!(diff.files[2].content, Content::Repository);
    assert!(lines(&diff.files[1])[0].contains("Subproject commit "));
}

#[tokio::test]
async fn s4_says_why_there_is_nothing_to_read() {
    let dir = tempdir().unwrap();
    let error = read(dir.path().into(), Scope::Uncommitted).await.unwrap_err();
    assert_eq!(error.message, "The selected folder is not a working Git repository.");
    assert_eq!(totals(dir.path().into()).await.unwrap(), None);
    let error = read(dir.path().join("gone"), Scope::Uncommitted).await.unwrap_err();
    assert_eq!(error.message, "The repository folder is no longer available.");
}

#[tokio::test]
async fn s4_the_prefixes_of_the_settings_hide_nothing() {
    let (_dir, root) = with_origin();
    git(&root, &["config", "diff.srcPrefix", "old/"]);
    git(&root, &["config", "diff.dstPrefix", "new/"]);
    fs::write(root.join("a.txt"), "one\n2\nthree\n").unwrap();
    assert_eq!(list(&uncommitted(&root).await), ["M a.txt +1 -1"]);
}

#[tokio::test]
async fn s4_the_totals_have_every_file_and_not_the_lines_of_a_huge_new_one() {
    let (_dir, root) = with_origin();
    for file in 0..5_010 {
        fs::write(root.join(format!("{file}.txt")), "x\n").unwrap();
    }
    commit(&root, "many");
    fs::write(root.join("new.txt"), "x\n").unwrap();
    let huge = fs::File::create(root.join("huge.txt")).unwrap();
    std::io::Write::write_all(&mut &huge, &[b'x'; 10_000]).unwrap();
    huge.set_len(1 << 40).unwrap();
    let start = std::time::Instant::now();
    let Totals { added, removed, .. } = totals(root).await.unwrap().unwrap();
    assert_eq!((added, removed), (5_011, 0));
    assert!(start.elapsed() < std::time::Duration::from_secs(20));
}
