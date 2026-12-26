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
use iced::{Point, Rectangle, Size};
use iced_test::selector::id;
use talo_app::Message;
use talo_app::side_panel::files::{self, FIELD, OpenFile};
use talo_app::close_dialog;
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
            let claude = common::claude::fake().display();
            std::env::set_var("PATH", format!("{}:{claude}:/usr/bin:/bin", bin.path().display()));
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
        self.key_with(keyboard::Key::Named(named), Modifiers::empty()).await;
    }

    /// Cmd and a letter.
    async fn command(&mut self, letter: &str) {
        self.key_with(keyboard::Key::Character(letter.into()), Modifiers::COMMAND).await;
    }

    async fn key_with(&mut self, key: keyboard::Key, modifiers: Modifiers) {
        let event = keyboard::Event::KeyPressed {
            key: key.clone(),
            modified_key: key,
            physical_key: key::Physical::Unidentified(key::NativeCode::Unidentified),
            location: Location::Standard,
            modifiers,
            text: None,
            repeat: false,
        };
        self.window.key(event).await;
        self.rest().await;
    }

    fn open(&self) -> Option<OpenFile<'_>> {
        self.window.app.side_file(self.tab())
    }

    /// Opens a file and leaves the caret at its start.
    async fn edit(&mut self, name: &str, line: &str) {
        self.press(name).await;
        let line = self.window.visible(line).expect("its first line");
        self.window.click(Point::new(line.x + 1.0, line.y + 10.0)).await;
        self.rest().await;
    }

    fn unsaved(&self) -> bool {
        self.open().unwrap().unsaved
    }

    fn on_disk(&self, file: &str) -> String {
        fs::read_to_string(self.repo.path().join(file)).unwrap()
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

#[tokio::test(flavor = "multi_thread")]
async fn s17_a_long_line_is_read_whole_in_the_width_of_the_panel() {
    let long = "word ".repeat(100) + "last";
    let mut place = place(&[("a.txt", &format!("{long}\nsecond\n"))]).await;
    place.files().await;
    place.press("a.txt").await;
    let panel = place.window.visible(id("side-panel")).unwrap();
    let first = place.window.visible(long.as_str()).unwrap();
    assert!(first.height >= 6.0 * 20.0, "it goes on below: {}", first.height);
    assert!(first.x + first.width <= panel.x + panel.width + 0.5);
    assert_eq!(place.top("second"), first.y + first.height, "the next one is under all of it");

    // With more room, fewer rows.
    place.tool("side-panel-maximize").await;
    let wide = place.window.visible(long.as_str()).unwrap();
    assert!(wide.height < first.height);
    assert_eq!(place.top("second"), wide.y + wide.height);
}

#[tokio::test(flavor = "multi_thread")]
async fn s18_a_file_is_changed_and_saved() {
    let mut place = place(&FILES).await;
    place.files().await;
    place.press("src").await;
    place.edit("main.rs", "fn main() {").await;
    place.window.write("// a").await;
    place.key(Named::Enter).await;
    assert!(place.unsaved());
    assert_eq!(place.on_disk("src/main.rs"), FILES[0].1, "not yet");
    assert!(place.window.visible(files::SAVE).is_some());
    place.command("s").await;
    let wanted = format!("// a\n{}", FILES[0].1);
    assert_eq!(place.on_disk("src/main.rs"), wanted);
    assert_eq!((place.unsaved(), place.open().unwrap().text), (false, Some(wanted.as_str())));
    assert!(place.window.visible(files::SAVE).is_none());

    // Undone (the line, and each word) it is another change, and Save is also a button.
    for _ in 0..3 {
        place.command("z").await;
    }
    assert!(place.unsaved());
    place.press(files::SAVE).await;
    assert_eq!(place.on_disk("src/main.rs"), FILES[0].1);

    // What is selected is copied, or cut.
    place.edit("fn main() {", "fn main() {").await;
    place.command("a").await;
    place.command("c").await;
    place.command("x").await;
    assert_eq!(place.window.copied, [FILES[0].1, FILES[0].1]);
    assert!(place.window.visible(files::EMPTY_FILE).is_some());
    place.press(files::DISCARD).await;
    assert!(!place.unsaved());
    assert!(place.window.visible("fn main() {").is_some());
}

#[tokio::test(flavor = "multi_thread")]
async fn s18_the_keys_are_of_the_text_until_esc() {
    let mut place = place(&FILES).await;
    place.files().await;
    place.edit("b2.txt", "two").await;
    for named in [Named::ArrowRight, Named::ArrowDown, Named::End, Named::Home, Named::ArrowLeft] {
        place.key(named).await;
    }
    assert_eq!(place.path(), Some("b2.txt"), "the arrows move the caret");
    place.key(Named::Escape).await;
    assert_eq!(place.path(), Some("b2.txt"), "Esc leaves the text");
    place.window.write("x").await;
    assert!(!place.unsaved());
    place.key(Named::Escape).await;
    assert_eq!(place.path(), None, "and then the file");
}

#[tokio::test(flavor = "multi_thread")]
async fn s18_what_is_not_saved_waits_for_the_file_to_be_opened_again() {
    let mut place = place(&FILES).await;
    let tab = place.files().await;
    place.edit("b2.txt", "two").await;
    place.window.write("1").await;
    place.rest().await;
    place.tool("file-back").await;
    place.press("b10.txt").await;
    assert_eq!((place.path(), place.unsaved()), (Some("b10.txt"), false));
    place.tool("file-back").await;
    place.press("b2.txt").await;
    assert!(place.unsaved() && place.window.visible("1two").is_some());

    // Also after its tab is closed, and in another thread of the same folder.
    place.window.send(Message::SidePanel(Event::Close(tab))).await;
    let two = place.threads[1].clone();
    place.window.send(Message::Open(two)).await;
    place.files().await;
    place.press("b2.txt").await;
    assert!(place.unsaved() && place.window.visible("1two").is_some());
    place.press(files::SAVE).await;
    assert_eq!(place.on_disk("b2.txt"), "1two");
}

#[tokio::test(flavor = "multi_thread")]
async fn s18_what_an_agent_writes_meanwhile_is_not_lost() {
    let mut place = place(&FILES).await;
    place.files().await;
    place.edit("b2.txt", "two").await;
    place.window.write("1").await;
    write(place.repo.path(), "b2.txt", "agent");
    place.command("s").await;
    assert_eq!(place.on_disk("b2.txt"), "agent", "it is not written over");
    assert!(place.window.visible(files::CHANGED).is_some() && place.unsaved());
    place.press(files::OVERWRITE).await;
    assert_eq!(place.on_disk("b2.txt"), "1two");
    assert!(place.window.visible(files::CHANGED).is_none() && !place.unsaved());

    // Told as soon as it is read again; what is there is taken instead.
    place.edit("1two", "1two").await;
    place.window.write("2").await;
    write(place.repo.path(), "b2.txt", "agent again");
    place.window.send(Message::WindowFocused(true)).await;
    place.rest().await;
    assert!(place.window.visible(files::CHANGED).is_some());
    assert!(place.window.visible("21two").is_some(), "mine is still there");
    place.press(files::RELOAD).await;
    assert!(place.window.visible("agent again").is_some() && !place.unsaved());
    assert_eq!(place.on_disk("b2.txt"), "agent again");
    place.edit("agent again", "agent again").await;
    place.command("z").await;
    assert!(place.window.visible("21two").is_some(), "and even so it can be undone");

    fs::remove_file(place.repo.path().join("b2.txt")).unwrap();
    place.command("s").await;
    assert!(place.window.visible(files::GONE).is_some() && place.unsaved());
    assert!(!place.repo.path().join("b2.txt").exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn s18_a_file_that_would_lose_something_is_only_read() {
    let mut place = place(&[("a.txt", "a")]).await;
    fs::write(place.repo.path().join("latin.txt"), b"caf\xe9").unwrap();
    place.files().await;
    place.edit("latin.txt", "caf\u{fffd}").await;
    place.window.write("x").await;
    place.rest().await;
    assert!(!place.unsaved() && place.window.visible(files::NOT_UTF8).is_some());
    place.command("a").await;
    place.command("x").await;
    assert_eq!(place.window.copied, ["caf\u{fffd}"]);
    assert!(place.window.visible("caf\u{fffd}").is_some());
}

#[tokio::test(flavor = "multi_thread")]
async fn s18_the_app_asks_before_it_closes_with_changes_that_are_not_saved() {
    let mut place = place(&FILES).await;
    place.files().await;
    place.edit("b2.txt", "two").await;
    assert!(!place.window.app.is_busy());
    place.window.write("1").await;
    assert!(place.window.app.is_busy(), "macOS does not end it by itself");
    place.window.send(Message::QuitRequested).await;
    let title = close_dialog::unsaved_title(&["b2.txt"]);
    assert_eq!(title, "b2.txt has changes that are not saved");
    assert!(place.window.visible(title.as_str()).is_some());
    place.press(close_dialog::CANCEL).await;
    assert!(!place.window.app.exiting() && place.unsaved());

    // One that can not be saved keeps it open.
    write(place.repo.path(), "b2.txt", "agent");
    place.window.send(Message::QuitRequested).await;
    place.press(close_dialog::SAVE).await;
    assert!(!place.window.app.exiting() && place.unsaved());
    assert_eq!(place.on_disk("b2.txt"), "agent");
    place.press(files::OVERWRITE).await;
    place.edit("1two", "1two").await;
    place.window.write("2").await;
    place.window.send(Message::QuitRequested).await;
    place.window.press(close_dialog::SAVE).await;
    place.window.wait(Duration::from_millis(100)).await;
    assert!(place.window.app.exiting());
    assert_eq!(place.on_disk("b2.txt"), "21two");
}

#[tokio::test(flavor = "multi_thread")]
async fn s18_the_app_closes_without_the_changes_if_it_is_told_to() {
    let mut place = place(&FILES).await;
    place.files().await;
    place.edit("b2.txt", "two").await;
    place.window.write("1").await;
    place.window.send(Message::QuitRequested).await;
    place.window.press(close_dialog::DISCARD).await;
    assert!(place.window.app.exiting());
    assert_eq!(place.on_disk("b2.txt"), "two");
}

/// `Close Without Saving` was for that time: the app stayed open, with an agent that failed meanwhile.
#[tokio::test(flavor = "multi_thread")]
async fn s18_the_app_asks_again_after_it_stayed_open() {
    let mut place = place(&FILES).await;
    place.files().await;
    place.edit("b2.txt", "two").await;
    place.window.write("1").await;
    let run = common::claude::start(&mut place.window.app, "muere");
    place.window.send(Message::QuitRequested).await;
    place.window.press(close_dialog::DISCARD).await;
    assert!(!place.window.app.exiting(), "the agent works");
    place.window.finish(run).await;
    assert_eq!(place.window.app.composer_text().trim(), "muere");
    place.window.send(Message::QuitRequested).await;
    assert!(!place.window.app.exiting());
    assert!(place.window.visible(close_dialog::unsaved_title(&["b2.txt"])).is_some());
}

#[tokio::test(flavor = "multi_thread")]
async fn s18_what_is_not_saved_of_a_file_that_is_gone_can_be_opened() {
    let mut place = place(&FILES).await;
    place.files().await;
    place.edit("b2.txt", "two").await;
    place.window.write("1").await;
    place.rest().await;
    place.tool("file-back").await;
    assert!(place.window.visible(files::ONLY_HERE).is_none());
    place.press("b10.txt").await;
    fs::remove_file(place.repo.path().join("b2.txt")).unwrap();
    place.window.send(Message::QuitRequested).await;
    place.press(close_dialog::SAVE).await;
    assert!(!place.window.app.exiting());
    place.window.send(Message::WindowFocused(true)).await;
    place.rest().await;
    place.tool("file-back").await;
    assert!(place.window.visible(files::ONLY_HERE).is_some());
    place.press("b2.txt").await;
    assert!(place.unsaved() && place.window.visible("1two").is_some());
    assert!(place.window.visible(files::GONE).is_some());

    // Also when the whole folder is gone, open or not.
    let (repo, away) = (place.repo.path().to_owned(), place.repo.path().with_extension("away"));
    fs::rename(&repo, &away).unwrap();
    place.window.send(Message::WindowFocused(true)).await;
    place.rest().await;
    assert!(place.window.visible("1two").is_some());
    place.tool("file-back").await;
    assert!(place.window.visible("The repository folder is no longer available.").is_some());
    place.press("b2.txt").await;
    assert!(place.unsaved() && place.window.visible("1two").is_some());
    fs::rename(&away, &repo).unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn s18_the_caret_is_always_seen() {
    let text: String = (0..500).map(|line| format!("line {line}\n")).collect();
    let mut place = place(&[("a.txt", &text)]).await;
    place.files().await;
    place.edit("a.txt", "line 0").await;
    let down = keyboard::Key::Named(Named::ArrowDown);
    place.key_with(down, Modifiers::COMMAND).await;
    assert!(place.window.visible("line 499").is_some() && place.window.visible("line 0").is_none());
    place.window.write("end").await;
    place.rest().await;
    assert!(place.window.visible("end").is_some());
    let up = keyboard::Key::Named(Named::ArrowUp);
    place.key_with(up, Modifiers::COMMAND).await;
    assert!(place.window.visible("line 0").is_some());
    for _ in 0..60 {
        place.key(Named::ArrowDown).await;
    }
    assert!(place.window.visible("line 60").is_some());
    assert!(place.window.visible("line 0").is_none());
}
