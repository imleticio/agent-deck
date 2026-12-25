//! The files of the side panel (S5): the tree, its search and the file that is open, over real folders.

mod common;

use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::Path;
use std::process::Command;
use std::sync::OnceLock;
use std::time::Duration;

use common::boot;
use common::window::Window;
use iced::keyboard::{self, Location, Modifiers, key};
use iced::{Rectangle, Size};
use iced_test::selector::id;
use talo_app::Message;
use talo_app::side_panel::files::{self, FIELD, OpenFile};
use talo_app::side_panel::{Event, Kind, TabId};
use talo_core::Core;
use tempfile::{TempDir, tempdir};

const SIZE: Size = Size::new(1280.0, 800.0);

/// `open` writes what it is asked here.
fn env() -> &'static Path {
    static ENV: OnceLock<TempDir> = OnceLock::new();
    ENV.get_or_init(|| {
        let bin = tempdir().unwrap();
        let program = bin.path().join("open");
        let asked = bin.path().join("asked");
        let script = format!("#!/bin/sh\nprintf '%s\\n' \"$@\" >> '{}'\n", asked.display());
        fs::write(&program, script).unwrap();
        fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
        // SAFETY: set once, before any test of this binary starts a Core.
        unsafe {
            std::env::set_var("PATH", format!("{}:/usr/bin:/bin", bin.path().display()));
            std::env::set_var("HOME", "/var/empty");
        }
        bin
    })
    .path()
}

fn git(repo: &Path, args: &[&str]) {
    let output = Command::new("git").args(args).current_dir(repo).output().unwrap();
    assert!(output.status.success(), "git {args:?}");
}

fn write(repo: &Path, file: &str, text: &str) {
    let path = repo.join(file);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

/// A repository with some files, and a thread per title in it, the first one open.
struct Place {
    window: Window,
    threads: Vec<String>,
    repo: TempDir,
    _data: TempDir,
}

async fn place(files: &[(&str, &str)]) -> Place {
    env();
    let (data, repo) = (tempdir().unwrap(), tempdir().unwrap());
    git(repo.path(), &["init", "-q", "-b", "main"]);
    for (file, text) in files {
        write(repo.path(), file, text);
    }
    git(repo.path(), &["add", "."]);
    git(repo.path(), &[
        "-c", "user.name=Talo", "-c", "user.email=talo@example.com", "-c", "commit.gpgsign=false",
        "commit", "-q", "--allow-empty", "-m", "first",
    ]);
    let core = Core::initialize(data.path().to_owned()).unwrap();
    let mut threads = Vec::new();
    for title in ["One", "Two"] {
        let path = Some(repo.path().to_str().unwrap().to_owned());
        threads.push(core.create_conversation(None, title.into(), path).await.unwrap().id);
    }
    drop(core);
    let mut window = Window::open(boot(data.path().to_owned()).await, SIZE).await;
    window.send(Message::Open(threads[0].clone())).await;
    Place { window, threads, repo, _data: data }
}

const FILES: [(&str, &str); 6] = [
    ("src/main.rs", "fn main() {\n    println!(\"hi\");\n}\n"),
    ("src/view/list.rs", "// a list\n"),
    ("docs/readme.md", "# Docs\n"),
    ("b10.txt", "ten"),
    ("b2.txt", "two"),
    ("empty.txt", ""),
];

impl Place {
    /// Opens the files and waits for them.
    async fn files(&mut self) -> TabId {
        self.window.send(Message::SidePanel(Event::Open(Kind::Files))).await;
        self.rest().await;
        self.tab()
    }

    fn tab(&self) -> TabId {
        self.window.app.side_tab().expect("the files are shown").0
    }

    /// Lets what is read arrive, and what moves get to its place.
    async fn rest(&mut self) {
        self.window.wait(Duration::from_millis(100)).await;
        for _ in 0..500 {
            if !self.window.moves() {
                return;
            }
            self.window.wait(Duration::from_millis(16)).await;
        }
        panic!("it never rests");
    }

    /// Finding the colors takes long when it is not optimized.
    async fn colored(&mut self) {
        for _ in 0..200 {
            if self.open().is_some_and(|file| file.colored) {
                return;
            }
            self.window.wait(Duration::from_millis(100)).await;
        }
        panic!("it has no colors");
    }

    fn top(&mut self, name: &str) -> f32 {
        self.window.visible(name).unwrap_or_else(|| panic!("{name} is not there")).y
    }

    /// Those of `names` that are there, from top to bottom.
    fn seen(&mut self, names: &[&'static str]) -> Vec<&'static str> {
        let place = |name: &&'static str| Some((self.window.visible(*name)?.y, *name));
        let mut seen: Vec<_> = names.iter().filter_map(place).collect();
        seen.sort_by(|a, b| a.0.total_cmp(&b.0));
        seen.into_iter().map(|(_, name)| name).collect()
    }

    async fn press(&mut self, name: &str) {
        self.window.press(name.to_owned()).await;
        self.rest().await;
    }

    async fn tool(&mut self, name: &'static str) {
        self.window.press(id(name)).await;
        self.rest().await;
    }

    async fn key(&mut self, named: key::Named) {
        let key = keyboard::Key::Named(named);
        let event = keyboard::Event::KeyPressed {
            key: key.clone(),
            modified_key: key,
            physical_key: key::Physical::Unidentified(key::NativeCode::Unidentified),
            location: Location::Standard,
            modifiers: Modifiers::empty(),
            text: None,
            repeat: false,
        };
        self.window.key(event).await;
        self.rest().await;
    }

    fn open(&self) -> Option<OpenFile<'_>> {
        self.window.app.side_file(self.tab())
    }

    fn path(&self) -> Option<&str> {
        self.open().map(|file| file.path)
    }
}

use key::Named;

#[tokio::test(flavor = "multi_thread")]
async fn s5_the_tree_has_the_folders_first_and_opens_and_closes_them_with_motion() {
    let mut place = place(&FILES).await;
    write(place.repo.path(), ".gitignore", "out/\n");
    write(place.repo.path(), "out/a.o", "");
    write(place.repo.path(), "new.txt", "");
    place.files().await;
    let all = ["docs", "src", ".gitignore", "b2.txt", "b10.txt", "empty.txt", "new.txt", "view",
        "main.rs", "list.rs", "out"];
    assert_eq!(place.seen(&all), all[..7], "folders first, numbers by their value, none ignored");

    let before = place.top("b2.txt");
    place.window.press("src").await;
    assert!(place.window.moves(), "it unfolds");
    place.rest().await;
    assert_eq!(place.top("b2.txt"), before + 2.0 * 28.0);
    let [folder, inside] = ["src", "view"].map(|name| place.window.visible(name).unwrap());
    assert!(inside.x > folder.x, "indented");
    assert_eq!(place.seen(&["src", "view", "main.rs", "list.rs"]), ["src", "view", "main.rs"]);

    place.window.press("src").await;
    assert!(place.window.moves(), "it folds");
    place.rest().await;
    assert_eq!(place.top("b2.txt"), before);
    assert!(place.window.visible("main.rs").is_none());

    // Behind other windows nothing moves.
    let unseen = talo_app::by_project::Event::Visible(false);
    place.window.send(Message::ByProject(unseen)).await;
    place.window.press("src").await;
    assert_eq!(place.top("b2.txt"), before + 2.0 * 28.0, "it is open at once");
}

#[tokio::test(flavor = "multi_thread")]
async fn s5_a_click_shows_a_file_over_the_tree_and_back() {
    let mut place = place(&FILES).await;
    place.files().await;
    place.press("src").await;
    place.window.press("main.rs").await;
    assert!(place.window.moves(), "it slides in");
    place.rest().await;
    let file = place.open().unwrap();
    assert_eq!((file.path, file.text), ("src/main.rs", Some(FILES[0].1)));
    place.colored().await;
    let covered = place.window.visible(id("file-back")).expect("a way back");
    let panel = place.window.visible(id("side-panel")).unwrap();
    assert!(covered.x < panel.x + 20.0, "it takes the place of the tree");
    assert_eq!(place.window.count("main.rs"), 3, "its tab, its heading and its line");

    place.tool("file-copy").await;
    place.tool("file-copy-path").await;
    assert_eq!(place.window.copied, [FILES[0].1, "src/main.rs"]);
    place.tool("file-reveal").await;
    let repo = place.repo.path().canonicalize().unwrap();
    let wanted = format!("-R\n{}\n", repo.join("src/main.rs").display());
    let mut asked = String::new();
    for _ in 0..100 {
        asked = fs::read_to_string(env().join("asked")).unwrap_or_default();
        if asked == wanted {
            break;
        }
        place.window.wait(Duration::from_millis(50)).await;
    }
    assert_eq!(asked, wanted);

    place.tool("file-back").await;
    assert_eq!(place.path(), None);
    assert!(place.window.visible("main.rs").is_some(), "the folder is still open");
    assert_eq!(place.window.count("Files"), 1, "its tab again");
}

#[tokio::test(flavor = "multi_thread")]
async fn s5_with_room_the_tree_and_the_file_are_side_by_side() {
    let mut place = place(&FILES).await;
    place.window.resize(Size::new(1600.0, 900.0)).await;
    place.files().await;
    place.tool("side-panel-maximize").await;
    place.press("b2.txt").await;
    assert_eq!(place.path(), Some("b2.txt"));
    assert!(place.window.visible(id("file-back")).is_none());
    let close = place.window.visible(id("file-close")).unwrap();
    let line = place.window.visible("b10.txt").expect("the tree is there").y;
    assert!(line > 0.0 && close.x > 1000.0);
    place.press("b10.txt").await;
    assert_eq!(place.open().unwrap().text, Some("ten"));

    // Narrow again, the file is what stays.
    place.tool("side-panel-maximize").await;
    assert!(place.window.visible(id("file-back")).is_some());
    place.tool("side-panel-maximize").await;
    place.tool("file-close").await;
    assert_eq!(place.path(), None);
}

#[tokio::test(flavor = "multi_thread")]
async fn s5_the_search_has_the_best_first_and_enter_opens_it() {
    let mut place = place(&FILES).await;
    place.files().await;
    // Just opened, the field has the keyboard.
    place.window.write("list").await;
    place.rest().await;
    assert!(place.window.visible("list").is_some(), "in the field");
    let all = ["list.rs", "src/view", "main.rs", "b2.txt", "docs"];
    assert_eq!(place.seen(&all).len(), 2, "the file and its folder");
    place.key(Named::Escape).await;
    assert_eq!(place.seen(&["docs", "src", "list.rs"]), ["docs", "src"], "Esc clears it");

    place.window.write("rs").await;
    place.rest().await;
    let order = place.seen(&["main.rs", "list.rs"]);
    assert_eq!(order.len(), 2);
    place.key(Named::ArrowDown).await;
    place.key(Named::Enter).await;
    assert_eq!(place.path().map(|path| path.rsplit('/').next().unwrap()), Some(order[1]));
    place.key(Named::Escape).await;
    assert_eq!(place.path(), None, "Esc goes back to what was found");
    place.key(Named::Escape).await;
    assert!(place.window.visible(order[1]).is_some(), "the tree is open where the file is");

    place.window.press(id(FIELD)).await;
    place.window.write("zzz").await;
    place.rest().await;
    assert!(place.window.visible(files::NO_MATCH).is_some());
}

#[tokio::test(flavor = "multi_thread")]
async fn s5_the_arrows_go_over_the_tree() {
    let mut place = place(&FILES).await;
    place.files().await;
    // docs, src
    place.key(Named::ArrowDown).await;
    place.key(Named::ArrowDown).await;
    place.key(Named::Enter).await;
    assert!(place.window.visible("main.rs").is_some(), "Enter opens the folder");
    place.press("src").await;
    assert!(place.window.visible("main.rs").is_none());
    // The tree has the keyboard now.
    place.key(Named::ArrowRight).await;
    place.key(Named::ArrowRight).await;
    place.key(Named::ArrowRight).await;
    assert!(place.window.visible("list.rs").is_some());
    place.key(Named::ArrowLeft).await;
    assert!(place.window.visible("list.rs").is_none());
    place.key(Named::ArrowLeft).await;
    place.key(Named::ArrowLeft).await;
    assert!(place.window.visible("main.rs").is_none(), "to its folder, and that one closes");
    place.key(Named::End).await;
    place.key(Named::Enter).await;
    assert_eq!(place.path(), Some("empty.txt"));
    assert!(place.window.visible(files::EMPTY_FILE).is_some());
}

#[tokio::test(flavor = "multi_thread")]
async fn s5_it_says_why_a_file_is_not_shown() {
    let mut place = place(&[("a.txt", "a")]).await;
    let repo = place.repo.path().to_owned();
    fs::write(repo.join("image.png"), b"\x89PNG\0").unwrap();
    fs::write(repo.join("large.log"), vec![b'a'; 1024 * 1024 + 1]).unwrap();
    symlink("/etc/hosts", repo.join("link")).unwrap();
    place.files().await;
    fs::remove_file(repo.join("a.txt")).unwrap();
    for (name, note) in [
        ("image.png", files::BINARY),
        ("large.log", files::TOO_LARGE),
        ("link", files::OUTSIDE),
        ("a.txt", files::GONE),
    ] {
        place.press(name).await;
        assert!(place.window.visible(note).is_some(), "{name}");
        assert_eq!(place.open().unwrap().text, None);
        place.tool("file-back").await;
    }
    assert_eq!(files::BINARY, "Binary file not shown");
    assert_eq!(files::TOO_LARGE, "File too large to show");
    assert_eq!(files::GONE, "This file is no longer here");
}

#[tokio::test(flavor = "multi_thread")]
async fn s5_a_folder_that_is_empty_or_gone_says_so_and_can_be_retried() {
    let mut place = place(&[]).await;
    place.files().await;
    assert!(place.window.visible(files::EMPTY_FOLDER).is_some());
    let (repo, away) = (place.repo.path().to_owned(), place.repo.path().with_extension("away"));
    fs::rename(&repo, &away).unwrap();
    place.window.send(Message::WindowFocused(true)).await;
    place.rest().await;
    assert!(place.window.visible("The repository folder is no longer available.").is_some());
    fs::rename(&away, &repo).unwrap();
    write(&repo, "a.txt", "a");
    place.press(files::RETRY).await;
    assert!(place.window.visible("a.txt").is_some());
}

#[tokio::test(flavor = "multi_thread")]
async fn s5_a_new_thread_that_loses_its_repository_says_so() {
    let mut place = place(&FILES).await;
    place.window.send(Message::NewConversation).await;
    place.rest().await;
    let path = place.window.app.draft().unwrap().repository.as_ref().map(|it| it.path.clone());
    assert!(path.is_some(), "the last one is suggested");
    place.files().await;
    assert!(place.window.visible("docs").is_some());
    place.window.send(Message::ClearRepository).await;
    place.rest().await;
    assert!(place.window.visible(files::NO_REPOSITORY).is_some());
    assert!(place.window.visible("docs").is_none());
}

#[tokio::test(flavor = "multi_thread")]
async fn s5_what_changes_in_the_folder_is_read_again_and_the_place_is_kept() {
    let mut place = place(&FILES).await;
    for index in 0..60 {
        write(place.repo.path(), &format!("many/file{index}.txt"), "x");
    }
    place.files().await;
    place.press("many").await;
    let top = place.top("many");
    let line = place.window.visible("file5.txt").unwrap().center();
    place.window.wheel_at(line, -300.0).await;
    place.rest().await;
    let scrolled = place.top("file20.txt");
    assert!(place.window.visible("many").is_none_or(|now| now.y < top));

    // The agent ends: the tree goes on where it was.
    write(place.repo.path(), "many/file9.5.txt", "");
    fs::remove_file(place.repo.path().join("many/file59.txt")).unwrap();
    place.window.send(Message::WindowFocused(true)).await;
    place.rest().await;
    assert_eq!(place.top("file20.txt"), scrolled + 28.0, "one more over it");

    // Also after another thread, and with the file that is open.
    let [one, two] = [0, 1].map(|index| place.threads[index].clone());
    place.press("file20.txt").await;
    place.colored().await;
    place.window.send(Message::Open(two)).await;
    assert!(place.window.app.side_tab().is_none());
    write(place.repo.path(), "many/file20.txt", "other");
    place.window.send(Message::Open(one)).await;
    assert!(!place.window.moves(), "it is there at once");
    place.rest().await;
    assert_eq!(place.open().unwrap().text, Some("other"));
    assert!(place.open().unwrap().colored, "it does not lose its colors on the way");
    place.tool("file-back").await;
    assert_eq!(place.top("file20.txt"), scrolled + 28.0);
}

#[tokio::test(flavor = "multi_thread")]
async fn s5_a_late_answer_is_ignored() {
    let mut place = place(&FILES).await;
    let tab = place.files().await;
    // Two are chosen before the first one is read.
    let row = |index| Message::Files(files::Event::Press(tab, index));
    let first = common::claude::outputs(place.window.app.update(row(2)));
    place.window.send(row(3)).await;
    place.rest().await;
    assert_eq!(place.open().unwrap().text, Some("ten"));
    place.window.finish(first).await;
    place.rest().await;
    assert_eq!((place.path(), place.open().unwrap().text), (Some("b10.txt"), Some("ten")));
    place.tool("file-back").await;

    // A search for what is not in the field any more.
    let search = |text: &str| Message::Files(files::Event::Search(tab, text.into()));
    let first = common::claude::outputs(place.window.app.update(search("list")));
    place.window.send(search("")).await;
    place.window.finish(first).await;
    place.rest().await;
    assert_eq!(place.seen(&["docs", "list.rs"]), ["docs"]);

    // One that arrives after its tab was closed.
    let last = common::claude::outputs(place.window.app.update(row(2)));
    place.window.send(Message::SidePanel(Event::Close(tab))).await;
    place.window.finish(last).await;
    assert!(place.window.app.launcher_shown());
}

#[tokio::test(flavor = "multi_thread")]
async fn s5_a_huge_folder_lays_out_only_what_is_on_screen() {
    let mut place = place(&[]).await;
    for index in 0..3000 {
        fs::write(place.repo.path().join(format!("f{index}")), "").unwrap();
    }
    place.files().await;
    assert!(place.window.visible("f0").is_some() && place.window.visible("f5").is_some());
    assert_eq!(place.window.count("f100"), 0);
    place.key(Named::ArrowDown).await;
    let list = place.window.visible("f0").unwrap();
    // The tree takes the keyboard and goes to its end.
    place.press("f0").await;
    place.tool("file-back").await;
    place.key(Named::End).await;
    let last: Rectangle = place.window.visible("f2999").expect("it is scrolled to it");
    assert!(last.y > list.y && last.y + last.height <= SIZE.height);
}
