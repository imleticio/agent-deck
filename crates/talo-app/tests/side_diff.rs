//! S4 (issue #40 CA2 to CA8): the diff of the side panel, with real repositories. `origin` is a folder.

mod common;

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;
use std::time::Duration;

use common::boot;
use common::window::Window;
use iced::{Point, Size, keyboard, mouse};
use iced_test::selector::id;
use talo_app::side_panel::diff::{self, NO_REPOSITORY};
use talo_app::popover::Key;
use talo_app::side_panel::{Event, Kind};
use talo_app::{Message, code_view};
use talo_core::Core;
use talo_core::diff::Scope;
use tempfile::{TempDir, tempdir};

const SIZE: Size = Size::new(1280.0, 800.0);

/// A `git` that waits while the file `slow` is in the folder of the repository.
fn env() {
    static ENV: OnceLock<TempDir> = OnceLock::new();
    ENV.get_or_init(|| {
        let bin = tempdir().unwrap();
        let git = bin.path().join("git");
        let script = "#!/bin/sh\nfor arg in \"$@\"; do last=$folder; folder=$arg\n\
             if [ \"$last\" = -C ]; then break; fi; done\n\
             case \" $* \" in *' diff '*) while [ -e \"$folder.slow\" ]; do sleep 0.02; done;; esac\n\
             exec /usr/bin/git \"$@\"\n";
        fs::write(&git, script).unwrap();
        fs::set_permissions(&git, fs::Permissions::from_mode(0o755)).unwrap();
        // SAFETY: set once, before any test of this binary starts git or a Core.
        unsafe {
            std::env::set_var("PATH", format!("{}:/usr/bin:/bin", bin.path().display()));
            std::env::set_var("SHELL", "/bin/sh");
            std::env::set_var("HOME", "/var/empty");
            std::env::remove_var("XDG_CONFIG_HOME");
        }
        bin
    });
}

fn git(folder: &Path, args: &[&str]) {
    let output = Command::new("/usr/bin/git")
        .args(["-c", "user.name=Talo", "-c", "user.email=talo@example.com"])
        .args(["-c", "commit.gpgsign=false"])
        .args(args)
        .current_dir(folder)
        .output()
        .unwrap();
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "git {args:?}: {error}");
}

fn commit(folder: &Path) {
    git(folder, &["add", "-A"]);
    git(folder, &["commit", "-q", "--allow-empty", "-m", "a commit"]);
}

fn numbered(name: &str, lines: usize) -> String {
    (1..=lines).map(|line| format!("{name} {line}\n")).collect()
}

/// Two repositories, `one` and `two`, each with a commit and a thread; the first thread is open.
struct Place {
    _dir: TempDir,
    root: PathBuf,
    window: Window,
    threads: [String; 2],
}

impl Place {
    async fn new() -> Self {
        env();
        let dir = tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let core = Core::initialize(root.join("data")).unwrap();
        let mut threads = Vec::new();
        for name in ["one", "two"] {
            let folder = root.join(name);
            fs::create_dir_all(folder.join("src")).unwrap();
            git(&folder, &["init", "-q", "-b", "main"]);
            fs::write(folder.join("src/main.rs"), "fn main() {\n\told();\n}\n").unwrap();
            commit(&folder);
            let path = folder.to_str().unwrap().to_owned();
            let new = core.create_conversation(None, name.into(), Some(path)).await.unwrap();
            threads.push(new.id);
        }
        drop(core);
        let mut window = Window::open(boot(root.join("data")).await, SIZE).await;
        window.send(Message::Open(threads[0].clone())).await;
        Self { _dir: dir, root, window, threads: threads.try_into().unwrap() }
    }

    fn write(&self, path: &str, text: impl AsRef<[u8]>) {
        fs::write(self.root.join(path), text).unwrap();
    }

    async fn send(&mut self, event: diff::Event) {
        self.window.send(Message::Diff(event)).await;
    }

    async fn open(&mut self) {
        self.window.send(Message::SidePanel(Event::Open(Kind::Diff))).await;
        self.rest().await;
    }

    /// Waits for what is read and colored, and for what moves.
    async fn rest(&mut self) {
        for _ in 0..200 {
            self.window.wait(Duration::from_millis(30)).await;
            let app = &self.window.app;
            let is_read = app.diff_scope().is_none() || app.diff_is_read();
            if is_read && !self.window.moves() {
                return;
            }
        }
        panic!("it never rests");
    }

    fn sees(&mut self, words: &str) -> bool {
        self.window.visible(words).is_some()
    }

    fn y(&mut self, words: &str) -> f32 {
        self.window.visible(words).unwrap_or_else(|| panic!("{words} is seen")).y
    }

    async fn wheel(&mut self, y: f32) {
        self.window.wheel_at(Point::new(1000.0, 400.0), y).await;
        self.rest().await;
    }

    /// Clicks right under the header, where a heading stays.
    async fn click_top(&mut self) {
        let header = self.window.visible(id("diff-refresh")).unwrap();
        self.window.click(Point::new(1000.0, header.y + header.height + 28.0 + 8.0 + 18.0)).await;
        self.rest().await;
    }

    fn slow(&self, name: &str) -> PathBuf {
        self.root.join(format!("{name}.slow"))
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn s4_ca2_ca3_the_files_with_their_letters_counts_and_lines() {
    let mut place = Place::new().await;
    place.write("one/src/main.rs", "fn main() {\n\tnew();\n\tmore();\n}\n");
    place.write("one/src/new.rs", "line\n".repeat(10));
    git(&place.root.join("one"), &["add", "src/new.rs"]);
    place.write("one/notes.txt", "note");
    place.open().await;
    assert_eq!(place.window.app.diff_scope(), Some(Scope::Uncommitted));
    for words in ["Uncommitted", "Branch", "All changes", "3 files", "main", "+13", "-1", "R"] {
        assert_eq!(place.sees(words), words != "R", "{words}");
    }
    let order = ["notes.txt", "main.rs", "new.rs"].map(|name| place.y(name));
    assert!(order[0] < order[1] && order[1] < order[2], "{order:?}");
    // The count of each heading is on its line.
    assert!((place.y("+10") - order[2]).abs() < 4.0 && (place.y("+2") - order[1]).abs() < 4.0);
    let app = &place.window.app;
    assert_eq!(
        app.diff_lines("src/main.rs").unwrap(),
        ["1,1|  fn main() {", "2,|-     old();", ",2|+     new();", ",3|+     more();", "3,4|  }"]
    );
    assert_eq!(app.diff_lines("notes.txt").unwrap(), ["1|+ note", "|  No newline at end of file"]);
    assert!(!place.window.moves(), "at rest there are no frames");
}

#[tokio::test(flavor = "multi_thread")]
async fn s4_ca3_between_what_changed_it_says_how_much_did_not() {
    let mut place = Place::new().await;
    place.write("one/a.txt", numbered("a", 40));
    commit(&place.root.join("one"));
    let text = numbered("a", 40).replace("a 10\n", "").replace("a 30\n", "other\r\n");
    place.write("one/a.txt", text);
    place.open().await;
    let lines = place.window.app.diff_lines("a.txt").unwrap();
    assert_eq!((&*lines[0], &*lines[4]), (",|  6 unmodified lines  ·  a 6", "10,|- a 10"));
    assert_eq!(lines[8], ",|  13 unmodified lines  ·  a 26");
    assert_eq!(lines[12..14], ["30,|- a 30", ",29|+ other␍"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn s4_ca3_the_lines_have_the_colors_of_their_language() {
    let mut place = Place::new().await;
    place.write("one/src/main.rs", "fn main() {\n\tlet a = \"text\";\n}\n");
    place.open().await;
    for _ in 0..200 {
        if place.window.app.diff_colored("src/main.rs") {
            break;
        }
        place.window.wait(Duration::from_millis(100)).await;
    }
    assert!(place.window.app.diff_colored("src/main.rs"));
    let lines = place.window.app.diff_lines("src/main.rs").unwrap();
    assert_eq!(lines[2], ",2|+     let a = \"text\";", "and the same text");
}

#[tokio::test(flavor = "multi_thread")]
async fn s4_ca3_the_heading_stays_and_folds_its_file() {
    let mut place = Place::new().await;
    for name in ["a", "b", "c"] {
        place.write(&format!("one/{name}.txt"), numbered(name, 200));
    }
    place.open().await;
    let top = place.y("a.txt");
    place.wheel(-(36.0 + 100.0 * code_view::LINE)).await;
    assert_eq!(place.window.app.diff_offset(), Some(36.0 + 100.0 * code_view::LINE));
    // The heading of the first one is over its lines: it folds it, and the next one comes under it.
    let click = Message::Diff(diff::Event::Refresh);
    place.window.send(click).await;
    place.click_top().await;
    assert_eq!(place.window.app.diff_offset(), Some(0.0));
    assert_eq!(place.y("a.txt"), top);
    assert!((place.y("b.txt") - top - 36.0).abs() < 1.0);
    // It unfolds with motion.
    place.window.press("a.txt").await;
    assert!(place.window.moves());
    place.rest().await;
    assert!(!place.sees("b.txt"));
}

#[tokio::test(flavor = "multi_thread")]
async fn s4_ca3_the_list_goes_to_a_file() {
    let mut place = Place::new().await;
    for name in ["a", "b", "c"] {
        place.write(&format!("one/{name}.txt"), numbered(name, 200));
    }
    place.open().await;
    let top = place.y("a.txt");
    place.window.press("3 files").await;
    assert!(place.window.visible(id("diff-list")).is_some());
    assert_eq!(place.window.count("b.txt"), 2, "in the list, and far under the first one");
    place.send(diff::Event::Key(Key::Down)).await;
    place.send(diff::Event::Key(Key::Enter)).await;
    place.rest().await;
    assert!(place.window.visible(id("diff-list")).is_none());
    assert!((place.y("b.txt") - top).abs() < 0.1);
    place.window.press("3 files").await;
    let escape = keyboard::Event::KeyPressed {
        key: keyboard::Key::Named(keyboard::key::Named::Escape),
        modified_key: keyboard::Key::Named(keyboard::key::Named::Escape),
        physical_key: keyboard::key::Physical::Code(keyboard::key::Code::Escape),
        location: keyboard::Location::Standard,
        modifiers: keyboard::Modifiers::empty(),
        text: None,
        repeat: false,
    };
    place.window.key(escape).await;
    assert!(place.window.visible(id("diff-list")).is_none());
}

#[tokio::test(flavor = "multi_thread")]
async fn s4_ca4_the_branch_against_its_base_and_all_together() {
    let mut place = Place::new().await;
    let one = place.root.join("one");
    git(&place.root, &["clone", "-q", "--bare", "one", "origin.git"]);
    git(&one, &["remote", "add", "origin", "../origin.git"]);
    git(&one, &["fetch", "-q", "origin"]);
    git(&one, &["switch", "-q", "-c", "feat/login"]);
    place.open().await;
    assert!(place.sees("No uncommitted changes"));
    place.window.press("Branch").await;
    assert!(place.window.moves(), "the mark slides");
    place.rest().await;
    assert!(place.sees("No changes against origin/main"));
    assert!(place.sees("feat/login vs origin/main"));

    place.write("one/login.txt", "a\nb\n");
    commit(&one);
    place.write("one/other.txt", "c\n");
    place.send(diff::Event::Refresh).await;
    place.rest().await;
    assert!(place.sees("login.txt") && !place.sees("other.txt"));
    place.window.press("All changes").await;
    place.rest().await;
    assert!(place.sees("login.txt") && place.sees("other.txt") && place.sees("+3"));
    // From the details of the thread.
    let (tab, _) = place.window.app.side_tab().unwrap();
    place.window.send(Message::SidePanel(Event::Close(tab))).await;
    place.send(diff::Event::Open(Scope::Branch)).await;
    place.rest().await;
    assert!(place.window.app.diff_scope() == Some(Scope::Branch) && !place.sees("other.txt"));
    place.window.press("Uncommitted").await;
    place.rest().await;
    assert!(!place.sees("login.txt") && place.sees("other.txt"));
    assert!(!place.sees("feat/login vs origin/main") && place.sees("feat/login"));
}

#[tokio::test(flavor = "multi_thread")]
async fn s4_ca5_read_again_it_keeps_the_place_the_folds_and_the_scope() {
    let mut place = Place::new().await;
    for name in ["b", "c", "d"] {
        place.write(&format!("one/{name}.txt"), numbered(name, 100));
    }
    place.open().await;
    place.window.press("b.txt").await;
    place.rest().await;
    place.wheel(-(36.0 * 2.0 + 500.0)).await;
    let offset = place.window.app.diff_offset().unwrap();
    // Equal, nothing changes.
    place.window.send(Message::WindowFocused(true)).await;
    place.rest().await;
    assert_eq!(place.window.app.diff_offset(), Some(offset));
    // A file comes before the one that is read: the same lines are seen.
    place.write("one/a.txt", numbered("a", 30));
    let slow = place.slow("one");
    fs::write(&slow, "").unwrap();
    place.window.send(Message::WindowFocused(true)).await;
    place.window.wait(Duration::from_millis(400)).await;
    assert!(place.sees("3 files"), "what there was stays meanwhile");
    // It is asked once more, not again and again.
    place.send(diff::Event::Refresh).await;
    fs::remove_file(&slow).unwrap();
    place.rest().await;
    assert!(place.sees("4 files"));
    assert_eq!(place.window.app.diff_offset(), Some(offset + 36.0 + 30.0 * code_view::LINE));

    // Another tab, and back.
    place.window.send(Message::SidePanel(Event::Open(Kind::Files))).await;
    place.window.send(Message::SidePanel(Event::Open(Kind::Diff))).await;
    place.rest().await;
    assert_eq!(place.window.app.diff_offset(), Some(offset + 36.0 + 30.0 * code_view::LINE));
    place.wheel(10_000.0).await;
    place.window.press("a.txt").await;
    place.rest().await;
    assert!((place.y("c.txt") - place.y("b.txt") - 36.0).abs() < 1.0, "it is still folded");
}

#[tokio::test(flavor = "multi_thread")]
async fn s4_ca5_another_thread_has_its_own_diff_never_the_one_before() {
    let mut place = Place::new().await;
    place.write("one/of-one.txt", numbered("one", 300));
    place.write("two/of-two.txt", "two\n");
    place.open().await;
    assert!(place.sees("of-one.txt"));
    // Its answer comes when the other thread is open.
    let slow = place.slow("one");
    fs::write(&slow, "").unwrap();
    place.write("one/late.txt", "late\n");
    place.send(diff::Event::Refresh).await;
    let [one, two] = place.threads.clone();
    place.window.send(Message::Open(two)).await;
    place.open().await;
    assert!(place.sees("of-two.txt") && !place.sees("of-one.txt"));
    fs::remove_file(&slow).unwrap();
    place.rest().await;
    assert!(place.sees("of-two.txt") && place.sees("1 file") && !place.sees("late.txt"));
    place.window.send(Message::Open(one)).await;
    place.rest().await;
    assert!(place.sees("late.txt") && place.sees("2 files"));
}

#[tokio::test(flavor = "multi_thread")]
async fn s4_ca5_a_late_answer_of_another_scope_is_not_shown() {
    let mut place = Place::new().await;
    place.write("one/a.txt", "a\n");
    let slow = place.slow("one");
    fs::write(&slow, "").unwrap();
    place.window.send(Message::SidePanel(Event::Open(Kind::Diff))).await;
    place.window.wait(Duration::from_millis(300)).await;
    place.window.wait(Duration::from_millis(300)).await;
    assert!(place.sees(diff::READING), "it takes more than a moment");
    place.send(diff::Event::Scope(Scope::Branch)).await;
    place.rest_late().await;
    assert!(place.sees("No base branch found"));
    fs::remove_file(&slow).unwrap();
    place.rest().await;
    place.window.wait(Duration::from_millis(300)).await;
    assert!(place.sees("No base branch found") && !place.sees("a.txt"));
    assert!(!place.sees("Retry"), "it would find none again");
    assert!(!place.window.moves());
}

impl Place {
    /// As [`Place::rest`], while something else is still being read.
    async fn rest_late(&mut self) {
        for _ in 0..4 {
            self.window.wait(Duration::from_millis(100)).await;
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn s4_ca6_what_is_not_shown_says_why() {
    let mut place = Place::new().await;
    place.write("one/logo.png", b"\0a");
    place.write("one/big.txt", numbered("big", 5_000));
    commit(&place.root.join("one"));
    place.write("one/logo.png", b"\0b");
    place.write("one/big.txt", "");
    place.write("one/huge.txt", "x".repeat(1_100_000));
    place.write("one/small.txt", "s\n");
    place.open().await;
    assert!(place.sees("Large diff (5,000 lines)"));
    assert!(place.sees("File too large to show") && place.sees("Binary file not shown"));
    let small = place.y("small.txt");
    place.window.press("Show diff").await;
    assert!(place.window.moves());
    place.rest().await;
    assert!(!place.sees("Large diff (5,000 lines)") && !place.sees("small.txt"));
    assert_eq!(place.window.app.diff_lines("big.txt").unwrap().len(), 5_000);
    // It is shown also when it is read again, and folds as the rest.
    place.send(diff::Event::Refresh).await;
    place.rest().await;
    assert!(!place.sees("small.txt"));
    place.window.press("big.txt").await;
    place.rest().await;
    assert!((small - place.y("small.txt") - 48.0).abs() < 1.0);
}

#[tokio::test(flavor = "multi_thread")]
async fn s4_ca7_many_files_and_lines_are_not_laid_out() {
    let mut place = Place::new().await;
    for file in 0..100 {
        place.write(&format!("one/f{file:03}.txt"), numbered("line", 1_000));
    }
    place.open().await;
    assert!(place.sees("100 files") && place.sees("+100000"));
    assert_eq!(place.window.count("f090.txt"), 0, "it is far");
    let started = std::time::Instant::now();
    for _ in 0..20 {
        let at = Point::new(1000.0, 400.0);
        place.window.mouse(at, mouse::Event::CursorMoved { position: at }).await;
    }
    // Unoptimized, with the whole window built each time.
    assert!(started.elapsed() < Duration::from_secs(5), "{:?}", started.elapsed());
    place.window.press("100 files").await;
    for _ in 0..90 {
        let _ = place.window.app.update(Message::Diff(diff::Event::Key(Key::Down)));
    }
    place.send(diff::Event::Key(Key::Enter)).await;
    place.rest().await;
    assert!(place.sees("f090.txt") && !place.sees("f001.txt"));
}

#[tokio::test(flavor = "multi_thread")]
async fn s4_ca7_only_the_files_of_the_list_that_are_seen_are_there() {
    let mut place = Place::new().await;
    for file in 0..300 {
        place.write(&format!("one/f{file:03}.txt"), numbered("line", 100));
    }
    place.open().await;
    place.window.press("300 files").await;
    place.rest().await;
    let list = place.window.visible(id("diff-list")).unwrap();
    assert_eq!(list.height, 368.0);
    assert!(place.window.seen("f005.txt").is_some());
    let there = |place: &mut Place| (0..300).filter(|file| place.window.count(&format!("f{file:03}.txt")) > 0).count();
    let count = there(&mut place);
    assert!(count < 80, "{count}, with those of the diff");
    // With the wheel, and with the keys, up to the end.
    place.window.wheel_at(list.center(), -150.0 * 30.0).await;
    place.rest().await;
    assert!(place.window.seen("f150.txt").is_some() && place.window.seen("f160.txt").is_some() && place.window.seen("f005.txt").is_none());
    place.window.wheel_at(list.center(), -100_000.0).await;
    place.rest().await;
    assert!(place.window.seen("f299.txt").is_some() && place.window.seen("f289.txt").is_some());
    place.send(diff::Event::Key(Key::Down)).await;
    place.rest().await;
    assert!(place.window.seen("f001.txt").is_some(), "the marked one is seen again");
    for _ in 0..120 {
        place.send(diff::Event::Key(Key::Down)).await;
    }
    place.rest().await;
    assert!(place.window.seen("f121.txt").is_some() && place.window.seen("f001.txt").is_none());
    let row = place.window.seen("f124.txt").unwrap();
    place.window.click(row.center()).await;
    place.rest().await;
    assert!(place.window.visible(id("diff-list")).is_none() && place.window.seen("f124.txt").is_some());
}

#[tokio::test(flavor = "multi_thread")]
async fn s4_ca8_empty_without_repository_and_with_its_folder_gone() {
    let mut place = Place::new().await;
    place.open().await;
    assert!(place.sees("No uncommitted changes"));
    place.write("one/a.txt", "a\n");
    place.send(diff::Event::Refresh).await;
    place.rest().await;
    assert!(place.sees("a.txt"));
    fs::rename(place.root.join("one"), place.root.join("away")).unwrap();
    place.send(diff::Event::Refresh).await;
    place.rest().await;
    assert!(place.sees("The repository folder is no longer available."));
    assert!(!place.sees("a.txt") && !place.sees("1 file"), "nothing old is shown");
    fs::rename(place.root.join("away"), place.root.join("one")).unwrap();
    place.window.press("Retry").await;
    place.rest().await;
    assert!(place.sees("a.txt"));
    assert_eq!(NO_REPOSITORY, "This thread has no repository");
}

#[tokio::test(flavor = "multi_thread")]
async fn s4_its_tab_is_forgotten_when_it_is_closed() {
    let mut place = Place::new().await;
    place.write("one/a.txt", "a\n");
    place.open().await;
    let (tab, _) = place.window.app.side_tab().unwrap();
    place.window.press("a.txt").await;
    place.window.press("All changes").await;
    place.window.send(Message::SidePanel(Event::Close(tab))).await;
    place.open().await;
    assert_eq!(place.window.app.diff_scope(), Some(Scope::Uncommitted));
    assert_eq!(place.window.app.diff_lines("a.txt").unwrap(), ["1|+ a"]);
}
