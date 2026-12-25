//! The files of a thread's folder (S5), with real repositories and real files.

use std::ffi::CString;
use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use talo_core::files::{
    Content, FOLDER_GONE, MAX_SIZE, Written, list, list_at_most, read, write as save,
};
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

fn write(folder: &Path, files: &[&str]) {
    for file in files {
        let path = folder.join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, *file).unwrap();
    }
}

fn place() -> (TempDir, PathBuf) {
    let dir = tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    (dir, root)
}

#[tokio::test]
async fn s5_lists_the_tracked_files_and_the_new_ones_but_not_those_ignored_or_deleted() {
    let (_dir, root) = place();
    let api = root.join("api");
    write(&api, &["a.txt", "gone.txt", "src/with space.rs", "src/ñ.rs", "kept.log"]);
    git(&api, &["init", "-q", "-b", "main"]);
    git(&api, &["add", "."]);
    git(&api, &["commit", "-q", "-m", "first"]);
    fs::write(api.join(".gitignore"), "*.log\nbuild/\n").unwrap();
    write(&api, &["new/one.txt", "out.log", "build/out.o"]);
    fs::remove_file(api.join("gone.txt")).unwrap();
    let listing = list(&api).await.unwrap();
    let wanted = [".gitignore", "a.txt", "kept.log", "new/one.txt", "src/with space.rs", "src/ñ.rs"];
    assert_eq!(listing.files, wanted);
    assert!(!listing.cut);
    assert_eq!(list(&api.join("src")).await.unwrap().files, ["with space.rs", "ñ.rs"]);
    let two = list_at_most(&api, 2).await.unwrap();
    assert!(two.files.len() == 2 && two.cut);
}

#[tokio::test]
async fn s5_the_files_of_submodules_are_listed_and_those_of_other_worktrees_are_not() {
    let (_dir, root) = place();
    let (api, lib) = (root.join("api"), root.join("lib"));
    for folder in [&api, &lib] {
        write(folder, &["a.txt"]);
        git(folder, &["init", "-q", "-b", "main"]);
        git(folder, &["add", "."]);
        git(folder, &["commit", "-q", "-m", "first"]);
    }
    git(&api, &["submodule", "--quiet", "add", lib.to_str().unwrap(), "lib"]);
    git(&api, &["worktree", "add", "-q", "trees/other"]);
    assert_eq!(list(&api).await.unwrap().files, [".gitmodules", "a.txt", "lib/a.txt"]);
}

#[tokio::test]
async fn s5_a_folder_outside_git_is_walked_with_a_bound() {
    let (_dir, root) = place();
    assert!(list(&root).await.unwrap().files.is_empty());
    write(&root, &["b.txt", "a/b/c.txt", "a/z.txt"]);
    symlink(&root, root.join("a/loop")).unwrap();
    assert_eq!(list(&root).await.unwrap().files, ["a/b/c.txt", "a/loop", "a/z.txt", "b.txt"]);
    let one = list_at_most(&root, 1).await.unwrap();
    assert_eq!(one.files, ["b.txt"], "the nearest ones");
    assert!(one.cut);
    let gone = list(&root.join("gone")).await.unwrap_err();
    assert_eq!(gone.kind, FOLDER_GONE);
    assert_eq!(gone.message, "The repository folder is no longer available.");
}

#[tokio::test]
async fn s5_reads_only_files_inside_the_folder() {
    let (_dir, root) = place();
    let api = root.join("api");
    write(&root, &["api/src/a.txt", "secret.txt", "api-2/b.txt"]);
    symlink(root.join("secret.txt"), api.join("out")).unwrap();
    symlink(root.join("api-2"), api.join("beside")).unwrap();
    symlink("src/a.txt", api.join("in")).unwrap();
    symlink("nothing", api.join("broken")).unwrap();
    let text = |text: &str| Content::Text(text.into());
    for (file, wanted) in [
        ("src/a.txt", text("api/src/a.txt")),
        ("in", text("api/src/a.txt")),
        ("out", Content::Outside),
        ("beside/b.txt", Content::Outside),
        ("../secret.txt", Content::Outside),
        ("/etc/hosts", Content::Outside),
        ("broken", Content::Gone),
        ("gone.txt", Content::Gone),
        ("src/a.txt/more", Content::Gone),
        ("src", Content::NotAFile),
    ] {
        assert_eq!(read(&api, file).await.unwrap(), wanted, "{file}");
    }
    let gone = read(&root.join("gone"), "a.txt").await.unwrap_err();
    assert_eq!(gone.kind, FOLDER_GONE);
}

#[tokio::test]
async fn s5_says_why_a_file_is_not_shown() {
    let (_dir, root) = place();
    let max = MAX_SIZE as usize;
    fs::write(root.join("image"), b"\x89PNG\0\0").unwrap();
    fs::write(root.join("full"), vec![b'a'; max]).unwrap();
    fs::write(root.join("large"), vec![b'a'; max + 1]).unwrap();
    fs::write(root.join("latin"), b"caf\xe9").unwrap();
    fs::write(root.join("mine"), "a").unwrap();
    fs::set_permissions(root.join("mine"), fs::Permissions::from_mode(0o000)).unwrap();
    let pipe = CString::new(root.join("pipe").to_str().unwrap()).unwrap();
    // SAFETY: a string that ends in a null.
    assert_eq!(unsafe { libc::mkfifo(pipe.as_ptr(), 0o600) }, 0);
    let read = async |file: &str| {
        let read = read(&root, file);
        tokio::time::timeout(Duration::from_secs(5), read).await.expect("it does not wait").unwrap()
    };
    assert_eq!(read("image").await, Content::Binary);
    assert!(matches!(read("full").await, Content::Text(text) if text.len() == max));
    assert_eq!(read("large").await, Content::TooLarge);
    assert_eq!(read("latin").await, Content::Text("caf\u{fffd}".into()));
    assert_eq!(read("mine").await, Content::NoPermission);
    assert_eq!(read("pipe").await, Content::NotAFile);
}

#[tokio::test]
async fn s5_a_name_that_is_not_text_does_not_hide_the_others() {
    use std::os::unix::ffi::OsStrExt;
    let (_dir, root) = place();
    write(&root, &["a.txt"]);
    git(&root, &["init", "-q", "-b", "main"]);
    git(&root, &["add", "."]);
    // The disk of a Mac does not take that name, but the index does.
    let entry = b"100644,e69de29bb2d1d6434b8b29ae775ad8c2e48c5391,\xff.txt";
    let status = Command::new("git")
        .args(["update-index", "--add", "--cacheinfo"])
        .arg(std::ffi::OsStr::from_bytes(entry))
        .current_dir(&root)
        .status();
    assert!(status.unwrap().success());
    assert_eq!(list(&root).await.unwrap().files, ["a.txt"]);
}

#[tokio::test]
async fn s5_a_submodule_with_broken_data_is_left_out() {
    let (_dir, root) = place();
    let (api, lib) = (root.join("api"), root.join("lib"));
    for folder in [&api, &lib] {
        write(folder, &["a.txt"]);
        git(folder, &["init", "-q", "-b", "main"]);
        git(folder, &["add", "."]);
        git(folder, &["commit", "-q", "-m", "first"]);
    }
    git(&api, &["submodule", "--quiet", "add", lib.to_str().unwrap(), "lib"]);
    fs::remove_file(api.join("lib/.git")).unwrap();
    fs::create_dir(api.join("lib/.git")).unwrap();
    let listing = tokio::time::timeout(Duration::from_secs(20), list(&api)).await;
    assert_eq!(listing.expect("it ends").unwrap().files, [".gitmodules", "a.txt"]);
}

/// What is in `folder`, by name: nothing else is left in it.
fn names(folder: &Path) -> Vec<String> {
    let entries = fs::read_dir(folder).unwrap();
    let mut names: Vec<_> =
        entries.map(|entry| entry.unwrap().file_name().into_string().unwrap()).collect();
    names.sort();
    names
}

#[tokio::test]
async fn s18_a_file_is_written_whole_and_keeps_what_it_was_like() {
    let (_dir, root) = place();
    let run = root.join("run.sh");
    fs::write(&run, "\u{feff}one\r\ntwo").unwrap();
    fs::set_permissions(&run, fs::Permissions::from_mode(0o751)).unwrap();
    let tagged = Command::new("xattr").args(["-w", "com.example.tag", "red"]).arg(&run).status();
    symlink("run.sh", root.join("link")).unwrap();

    let written = save(&root, "run.sh", "\u{feff}one\r\ntwo", "\u{feff}one\r\nthree\n").await;
    assert_eq!(written.unwrap(), Written::Done);
    assert_eq!(fs::read(&run).unwrap(), "\u{feff}one\r\nthree\n".as_bytes());
    assert_eq!(fs::metadata(&run).unwrap().permissions().mode() & 0o7777, 0o751);
    if tagged.is_ok_and(|status| status.success()) {
        let tag = Command::new("xattr").args(["-p", "com.example.tag"]).arg(&run).output().unwrap();
        assert_eq!(tag.stdout, b"red\n");
    }

    // Through a link, what it leads to; the link stays.
    let before = "\u{feff}one\r\nthree\n";
    assert_eq!(save(&root, "link", before, "").await.unwrap(), Written::Done);
    assert_eq!(fs::read(&run).unwrap(), b"");
    assert!(root.join("link").symlink_metadata().unwrap().is_symlink());
    assert_eq!(names(&root), ["link", "run.sh"]);
}

#[tokio::test]
async fn s18_a_file_that_is_not_as_it_was_read_is_left_alone() {
    let (_dir, root) = place();
    let api = root.join("api");
    write(&root, &["out.txt", "api/a.txt", "api/src/b.txt"]);
    fs::write(api.join("latin"), b"caf\xe9").unwrap();
    symlink("../out.txt", api.join("link")).unwrap();
    let changed = |text: &str| Written::Changed(Content::Text(text.into()));
    for (file, before, wanted) in [
        ("a.txt", "before", changed("api/a.txt")),
        // Read as `caf\u{fffd}`: written so, its letter would be lost.
        ("latin", "caf\u{fffd}", changed("caf\u{fffd}")),
        ("link", "out.txt", Written::Changed(Content::Outside)),
        ("../out.txt", "out.txt", Written::Changed(Content::Outside)),
        ("gone.txt", "", Written::Changed(Content::Gone)),
        ("src", "", Written::Changed(Content::NotAFile)),
    ] {
        assert_eq!(save(&api, file, before, "mine").await.unwrap(), wanted, "{file}");
    }
    assert_eq!(fs::read(api.join("a.txt")).unwrap(), b"api/a.txt");
    assert_eq!(fs::read(api.join("latin")).unwrap(), b"caf\xe9");
    assert_eq!(fs::read(root.join("out.txt")).unwrap(), b"out.txt");
    assert_eq!(names(&api), ["a.txt", "latin", "link", "src"]);
    let gone = save(&root.join("gone"), "a.txt", "", "mine").await.unwrap_err();
    assert_eq!(gone.kind, FOLDER_GONE);
}

#[tokio::test]
async fn s18_what_cannot_be_written_says_why_and_stays() {
    let (_dir, root) = place();
    write(&root, &["mine", "shut/a"]);
    let set = |name: &str, mode| {
        fs::set_permissions(root.join(name), fs::Permissions::from_mode(mode)).unwrap();
    };
    set("mine", 0o444);
    set("shut", 0o555);
    for (file, there) in [("mine", "mine"), ("shut/a", "shut/a")] {
        let error = save(&root, file, there, "other").await.unwrap_err();
        assert_eq!(error.message, "you do not have permission to change it");
        assert_eq!(fs::read(root.join(file)).unwrap(), there.as_bytes());
    }
    set("shut", 0o755);
    assert_eq!(names(&root.join("shut")), ["a"]);
    let large = "a".repeat(MAX_SIZE as usize + 1);
    let error = save(&root, "shut/a", "shut/a", &large).await.unwrap_err();
    assert_eq!(error.message, "it is larger than 1 MB");
}
