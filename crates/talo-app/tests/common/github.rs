//! A thread in a repository of a GitHub that is not there: `gh` is talo-core's `fake-gh.sh`, first on
//! `PATH`, and `origin` is pushed to a folder.

// Each test binary uses only some of it.
#![allow(dead_code)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;
use std::time::Duration;

use iced::Size;
use talo_app::Message;
use talo_app::side_panel::{Event, Kind, TabId};
use talo_core::Core;
use tempfile::{TempDir, tempdir};

use super::common::boot;
use super::common::window::Window;

pub struct Place {
    /// What `gh` answers, and the `log` of what it was asked.
    pub github: PathBuf,
    pub folder: PathBuf,
    /// Where `origin` is pushed.
    pub bare: PathBuf,
    /// What the browser was told to open, a line for each.
    pub opened: PathBuf,
    pub data: PathBuf,
    pub thread: String,
    pub other: String,
    _dir: TempDir,
}

fn program(path: &Path, text: &str) {
    fs::write(path, text).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

fn fake() -> &'static Path {
    static FAKE: OnceLock<TempDir> = OnceLock::new();
    let bin = FAKE.get_or_init(|| {
        let bin = tempdir().unwrap();
        let text = include_str!("../../../talo-core/tests/fixtures/fake-gh.sh");
        program(&bin.path().join("gh"), text);
        let path = std::env::var("PATH").unwrap();
        // SAFETY: set once, before any test of this binary runs a program.
        unsafe { std::env::set_var("PATH", format!("{}:{path}", bin.path().display())) };
        bin
    });
    bin.path()
}

pub fn git(folder: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .args(["-c", "user.name=Talo", "-c", "user.email=talo@example.com"])
        .args(["-c", "commit.gpgsign=false"])
        .args(args)
        .current_dir(folder)
        .output()
        .unwrap();
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "git {args:?}: {error}");
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

/// Two threads on `feat/x` of `repository`, a commit over `main`; the first one is open in a window.
pub async fn place(repository: &str) -> (Window, Place) {
    let github = fake().join("data").join(repository);
    fs::create_dir_all(&github).unwrap();
    fs::write(github.join("list.json"), "[]").unwrap();
    let repo = format!(r#"{{"nameWithOwner":"{repository}","defaultBranchRef":{{"name":"main"}}}}"#);
    fs::write(github.join("repo.json"), repo).unwrap();
    fs::write(github.join("created.json"), r#"{"number":12}"#).unwrap();

    let dir = tempdir().unwrap();
    let [folder, bare, data, opened] =
        ["work", "origin.git", "data", "opened"].map(|name| dir.path().join(name));
    fs::create_dir_all(&folder).unwrap();
    git(dir.path(), &["init", "-q", "--bare", "origin.git"]);
    git(&folder, &["init", "-q", "-b", "main"]);
    git(&folder, &["commit", "-q", "--allow-empty", "-m", "first"]);
    git(&folder, &["remote", "add", "origin", bare.to_str().unwrap()]);
    git(&folder, &["push", "-q", "origin", "main"]);
    git(&folder, &["remote", "set-url", "origin", &format!("git@github.com:{repository}.git")]);
    git(&folder, &["remote", "set-url", "--push", "origin", bare.to_str().unwrap()]);
    git(&folder, &["switch", "-q", "-c", "feat/x"]);
    git(&folder, &["commit", "-q", "--allow-empty", "-m", "Add the thing"]);

    let core = Core::initialize(data.clone()).unwrap();
    let path = folder.to_str().unwrap().to_owned();
    let thread = core.create_conversation(None, "One".into(), Some(path.clone())).await.unwrap().id;
    let other = core.create_conversation(None, "Two".into(), Some(path)).await.unwrap().id;
    drop(core);
    let opener = dir.path().join("open");
    program(&opener, &format!("#!/bin/sh\necho \"$1\" >> '{}'\n", opened.display()));
    let app = boot(data.clone()).await.with_link_opener(opener);
    let mut window = Window::open(app, Size::new(1280.0, 900.0)).await;
    window.send(Message::Open(thread.clone())).await;
    (window, Place { github, folder, bare, opened, data, thread, other, _dir: dir })
}

pub async fn open(window: &mut Window, kind: Kind) -> TabId {
    window.send(Message::SidePanel(Event::Open(kind))).await;
    window.app.side_tab().unwrap().0
}

/// Goes on until `text` is seen.
pub async fn until(window: &mut Window, text: &str) {
    for _ in 0..100 {
        if window.visible(text).is_some() {
            return;
        }
        window.wait(Duration::from_millis(50)).await;
    }
    panic!("{text:?} is never seen");
}

/// Lets what moves get to its place.
pub async fn rest(window: &mut Window) {
    for _ in 0..200 {
        if !window.moves() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(16)).await;
    }
    panic!("it never rests");
}

/// Waits until the browser was told to open `links`, and no other.
pub async fn opens(window: &mut Window, place: &Place, links: &[&str]) {
    let mut opened = String::new();
    for _ in 0..100 {
        opened = fs::read_to_string(&place.opened).unwrap_or_default();
        if opened.lines().count() >= links.len() {
            break;
        }
        window.wait(Duration::from_millis(50)).await;
    }
    assert_eq!(opened.lines().collect::<Vec<_>>(), links);
}
