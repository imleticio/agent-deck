//! S11: the card with the details of the thread, with real repositories whose origin is in the disk. The
//! programs that would leave the app (`open`, `scutil`) are fakes, and so are the editors that are found.

mod common;

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;
use std::time::Duration;

use common::claude::{fake, outputs, start};
use common::window::Window;
use common::{boot, claude};
use iced::keyboard::{self, Key, Location, Modifiers, key};
use iced::widget::text_editor;
use iced::{Point, Rectangle, Size};
use iced_test::selector::{Candidate, id};
use iced_test::Selector;
use talo_app::details::{
    ADD_SCRIPT, AGENT_WORKING, Event, FOLDER_GONE, Fault, Menu, NO_REPOSITORY, Pick, RETRY, Script, counts,
};
use talo_app::Message;
use talo_core::Core;
use talo_core::database::ProjectScript;
use talo_core::diff::Totals;
use talo_core::editors::{Installed, KNOWN};
use talo_core::models::ProjectFolder;
use tempfile::{TempDir, tempdir};

const SIZE: Size = Size::new(1280.0, 800.0);

/// The fake programs, before the others on the path.
fn env() {
    static ENV: OnceLock<TempDir> = OnceLock::new();
    ENV.get_or_init(|| {
        fake();
        let bin = tempdir().unwrap();
        let program = |name: &str, script: &str| {
            let path = bin.path().join(name);
            fs::write(&path, script).unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        };
        program("scutil", "#!/bin/sh\necho 'Test Laptop'\n");
        // What it was asked for goes to the folder it opens.
        program(
            "open",
            "#!/bin/sh\n[ \"$2\" = dev.zed.Zed ] && { echo 'It is damaged' >&2; exit 1; }\n\
             echo \"$*\" >>\"$3/../opened\"\n",
        );
        let path = format!("{}:{}", bin.path().display(), std::env::var("PATH").unwrap());
        // SAFETY: set once, before any test of this binary starts a Core or a shell.
        unsafe {
            std::env::set_var("PATH", path);
            std::env::set_var("SHELL", "/bin/sh");
            std::env::remove_var("XDG_CONFIG_HOME");
        }
        bin
    });
}

fn found() -> Vec<Installed> {
    let app = |(id, bundle): (&str, &'static str)| {
        let editor = KNOWN.iter().find(|editor| editor.id == id).unwrap();
        Installed { editor, bundle, path: PathBuf::from("/var/empty/none.app") }
    };
    [("vscode", "com.microsoft.VSCode"), ("zed", "dev.zed.Zed"), ("terminal", "com.apple.Terminal")].map(app).into()
}

fn git(folder: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .args(["-c", "user.name=Talo", "-c", "user.email=talo@example.com"])
        .args(["-c", "commit.gpgsign=false"])
        .args(args)
        .current_dir(folder)
        .output()
        .unwrap();
    assert!(output.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&output.stderr));
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

struct Place {
    _dir: TempDir,
    root: PathBuf,
}

impl Place {
    /// `api` on `main`, with `old`, `docs` in a worktree and `far` only in its origin.
    fn new() -> Self {
        env();
        let dir = tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let api = root.join("api");
        git(&root, &["init", "-q", "--bare", "-b", "main", "origin.git"]);
        git(&root, &["init", "-q", "-b", "main", "api"]);
        fs::write(api.join("a.txt"), "one").unwrap();
        git(&api, &["add", "."]);
        git(&api, &["commit", "-q", "-m", "first"]);
        git(&api, &["branch", "far"]);
        git(&api, &["remote", "add", "origin", "../origin.git"]);
        git(&api, &["push", "-q", "origin", "far", "main"]);
        git(&api, &["branch", "-q", "-D", "far"]);
        git(&api, &["switch", "-q", "-c", "old"]);
        fs::write(api.join("a.txt"), "old").unwrap();
        git(&api, &["commit", "-q", "-a", "-m", "old"]);
        git(&api, &["switch", "-q", "main"]);
        git(&api, &["worktree", "add", "-q", "../docs", "-b", "docs"]);
        Self { _dir: dir, root }
    }

    fn api(&self) -> PathBuf {
        self.root.join("api")
    }

    fn folder(&self, name: &str) -> String {
        self.root.join(name).to_str().unwrap().to_owned()
    }

    fn data(&self) -> PathBuf {
        self.root.join("data")
    }

    fn core(&self) -> Core {
        Core::initialize(self.data()).unwrap()
    }

    /// The project of `api`.
    async fn project(&self) -> String {
        match self.core().add_project(self.api()).await.unwrap() {
            ProjectFolder::Added(project) => project.id,
            other => panic!("{other:?}"),
        }
    }

    async fn thread(&self, project: Option<&str>, folder: Option<&str>) -> String {
        let folder = folder.map(|folder| self.folder(folder));
        let project = project.map(str::to_owned);
        self.core().create_conversation(project, "Fix login".into(), folder).await.unwrap().id
    }

    async fn window(&self) -> Window {
        let app = boot(self.data()).await.with_app_finder(found);
        Window::open(app, SIZE).await
    }

    /// A thread of the project in `api`, open with its card.
    async fn open(&self) -> (Window, String, String) {
        let project = self.project().await;
        let thread = self.thread(Some(&project), Some("api")).await;
        let mut window = self.window().await;
        window.send(Message::Open(thread.clone())).await;
        show(&mut window).await;
        (window, project, thread)
    }

    fn branch(&self) -> String {
        git(&self.api(), &["branch", "--show-current"])
    }

    fn preferences(&self) -> String {
        fs::read_to_string(self.data().join("preferences.json")).unwrap()
    }
}

async fn tell(window: &mut Window, event: Event) {
    window.send(Message::Details(event)).await;
}

async fn show(window: &mut Window) {
    tell(window, Event::Toggle).await;
    ready(window, |window| !window.app.details_shown_now() || window.count("Loading…") == 0).await;
    window.wait(Duration::from_millis(300)).await;
    rest(window).await;
}

async fn rest(window: &mut Window) {
    ready(window, |window| !window.moves()).await;
}

/// Waits for `done` as the tasks go on.
async fn ready(window: &mut Window, done: impl Fn(&mut Window) -> bool) {
    for _ in 0..200 {
        if done(window) {
            return;
        }
        window.wait(Duration::from_millis(25)).await;
    }
    panic!("it never happens");
}

async fn open_menu(window: &mut Window, menu: Menu) -> Vec<String> {
    tell(window, Event::Toggled(menu)).await;
    window.wait(Duration::from_millis(200)).await;
    window.app.details_options()
}

fn card(window: &mut Window) -> Option<Rectangle> {
    window.visible(id("details"))
}

/// Where `text` is seen on the card: the sidebar may say it too.
fn on_card(window: &mut Window, text: &str) -> Option<Rectangle> {
    seen_in(window, "details", text)
}

/// Where `text` is seen on the row over the message field.
fn on_place(window: &mut Window, text: &str) -> Option<Rectangle> {
    seen_in(window, "place", text)
}

fn seen_in(window: &mut Window, area: &'static str, mut text: &str) -> Option<Rectangle> {
    let card = window.visible(id(area))?;
    window.visible(|candidate: Candidate<'_>| match candidate {
        Candidate::Text { content, visible_bounds: Some(seen), .. }
            if content == text && card.contains(seen.center()) =>
        {
            text.select(candidate)
        }
        _ => None,
    })
}

fn named(named: key::Named) -> keyboard::Event {
    keyboard::Event::KeyPressed {
        key: Key::Named(named),
        modified_key: Key::Named(named),
        physical_key: key::Physical::Unidentified(key::NativeCode::Unidentified),
        location: Location::Standard,
        modifiers: Modifiers::empty(),
        text: None,
        repeat: false,
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn s11_the_card_comes_out_under_the_bar_with_its_rows_and_rests() {
    let place = Place::new();
    let project = place.project().await;
    let thread = place.thread(Some(&project), Some("api")).await;
    let mut window = place.window().await;
    window.send(Message::Open(thread)).await;
    assert!(card(&mut window).is_none() && !window.moves());
    window.press(id("details-toggle")).await;
    assert!(window.moves(), "it comes out");
    ready(&mut window, |window| on_card(window, "main").is_some()).await;
    ready(&mut window, |window| on_card(window, "Test Laptop").is_some()).await;
    rest(&mut window).await;
    let at = card(&mut window).expect("it is there");
    assert_eq!((at.width, SIZE.width - at.x - at.width), (280.0, 12.0));
    let mut last = 0.0;
    for row in ["Test Laptop", "Current checkout", "Open in VS Code", ADD_SCRIPT, "main"] {
        let y = on_card(&mut window, row).expect(row).y;
        assert!(y > last, "{row}");
        last = y;
    }
    assert!(window.visible(id("details-changes")).is_some());

    window.press(id("details-toggle")).await;
    assert!(window.moves(), "and goes back");
    assert!(card(&mut window).is_none(), "it is not pressed any more");
    rest(&mut window).await;
    assert!(!place.preferences().contains(r#""detailsVisible":true"#));
}

#[tokio::test(flavor = "multi_thread")]
async fn s11_a_narrow_chat_hides_it_unless_it_is_asked_for_there() {
    let place = Place::new();
    let other = place.thread(None, None).await;
    let (mut window, _, thread) = place.open().await;
    assert!(card(&mut window).is_some());
    window.press(id("side-panel-toggle")).await;
    rest(&mut window).await;
    assert!(card(&mut window).is_none() && window.app.details_visible(), "it is remembered");
    window.press(id("details-toggle")).await;
    rest(&mut window).await;
    assert!(card(&mut window).is_some(), "just asked for");
    window.send(Message::Open(other)).await;
    rest(&mut window).await;
    assert!(card(&mut window).is_some(), "the panel is not open in this one");
    window.send(Message::Open(thread)).await;
    rest(&mut window).await;
    assert!(card(&mut window).is_none(), "it was asked for before");
}

#[tokio::test(flavor = "multi_thread")]
async fn s11_it_only_takes_the_clicks_on_it() {
    let place = Place::new();
    let (mut window, ..) = place.open().await;
    let at = card(&mut window).unwrap();
    // The button of the bar is over it, at its right end.
    window.press(id("side-panel-toggle")).await;
    assert!(window.app.side_panel_open());
    rest(&mut window).await;
    window.press(id("side-panel-toggle")).await;
    rest(&mut window).await;
    window.click(Point::new(at.x + 5.0, at.y + 3.0)).await;
    assert!(window.app.details_shown_now());
}

#[tokio::test(flavor = "multi_thread")]
async fn s11_the_folder_opens_in_the_last_editor_chosen_or_the_first_found() {
    let place = Place::new();
    let (mut window, ..) = place.open().await;
    let opened = place.root.join("opened");
    let lines = || fs::read_to_string(&opened).unwrap_or_default().lines().count();
    window.press("Open in VS Code").await;
    ready(&mut window, |_| lines() == 1).await;
    let said = fs::read_to_string(&opened).unwrap();
    assert_eq!(said, format!("-b com.microsoft.VSCode {}\n", place.folder("api")));

    window.press(id("details-editors")).await;
    rest(&mut window).await;
    assert_eq!(window.app.details_options(), ["VS Code", "Zed", "Terminal"]);
    window.press("Terminal").await;
    ready(&mut window, |_| lines() == 2).await;
    assert_eq!(window.app.details_menu(), None);
    assert!(on_card(&mut window, "Open in Terminal").is_some());
    assert!(place.preferences().contains(r#""editor":"terminal""#), "{}", place.preferences());
    // It is remembered the next time.
    let mut again = place.window().await;
    tell(&mut again, Event::Apps(found())).await;
    assert_eq!(again.app.editor().unwrap().editor.id, "terminal");

    // Why it did not open is said under it.
    tell(&mut window, Event::Pick(Pick::Editor("zed"))).await;
    ready(&mut window, |window| window.count("Could not open it: It is damaged") == 1).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn s11_the_scripts_of_a_project_are_added_changed_run_and_deleted() {
    let place = Place::new();
    let (mut window, project, _) = place.open().await;
    window.press(id("details-add-script")).await;
    rest(&mut window).await;
    window.write("Test").await;
    window.key(named(key::Named::Tab)).await;
    window.write("echo ran > ran.txt").await;
    window.key(named(key::Named::Enter)).await;
    ready(&mut window, |window| !window.app.scripts().is_empty()).await;
    rest(&mut window).await;
    let stored = place.core().project_scripts(project.clone()).await.unwrap();
    assert_eq!((stored[0].name.as_str(), stored[0].command.as_str()), ("Test", "echo ran > ran.txt"));
    assert_eq!(window.app.scripts(), stored);
    let row = window.visible("Test").expect("its row");
    assert!(row.y < window.visible(id("details-add-script")).unwrap().y, "over what adds them");

    window.click(row.center()).await;
    let ran = place.api().join("ran.txt");
    ready(&mut window, |_| ran.exists()).await;
    assert!(window.app.side_panel_open(), "in a terminal of the panel");

    let script = stored[0].id.clone();
    tell(&mut window, Event::Script(Script::Edit(script.clone()))).await;
    tell(&mut window, Event::Script(Script::Name("Check".into()))).await;
    tell(&mut window, Event::Script(Script::Confirm)).await;
    ready(&mut window, |window| window.app.scripts()[0].name == "Check").await;

    // It asks before, and Esc leaves it.
    tell(&mut window, Event::Script(Script::Delete(script.clone()))).await;
    assert_eq!(window.count("Delete \"Check\"?"), 1);
    window.send(Message::Escape).await;
    assert_eq!((window.count("Delete \"Check\"?"), window.app.scripts().len()), (0, 1));
    tell(&mut window, Event::Script(Script::Delete(script))).await;
    // The bar has another one.
    window
        .press(|candidate: Candidate<'_>| match candidate {
            Candidate::Text { bounds, .. } if bounds.y > 300.0 => "Delete".select(candidate),
            _ => None,
        })
        .await;
    ready(&mut window, |window| window.app.scripts().is_empty()).await;
    assert!(place.core().project_scripts(project).await.unwrap().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn s11_the_dialog_of_a_script_keeps_what_is_written_until_it_is_whole() {
    let place = Place::new();
    let (mut window, project, _) = place.open().await;
    tell(&mut window, Event::Script(Script::Add)).await;
    rest(&mut window).await;
    window.write("Only a name").await;
    tell(&mut window, Event::Script(Script::Confirm)).await;
    assert_eq!(window.count("Save"), 1, "a command is missing");
    window.key(named(key::Named::Escape)).await;
    assert_eq!(window.count("Save"), 0);
    assert!(place.core().project_scripts(project.clone()).await.unwrap().is_empty());
    // One that was asked for before is late.
    let late = ProjectScript { id: "x".into(), name: "Late".into(), command: "late".into() };
    let late = Script::Listed { number: 1, project, result: Ok(vec![late]) };
    tell(&mut window, Event::Script(late)).await;
    assert!(window.app.scripts().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn s11_another_checkout_starts_a_thread_there_and_a_new_one_moves_to_it() {
    let place = Place::new();
    let (mut window, project, _) = place.open().await;
    let options = open_menu(&mut window, Menu::Checkouts).await;
    assert_eq!(options, ["api | main", "docs | docs"]);
    // The one in use is marked: down and Enter go to the other.
    window.key(named(key::Named::ArrowDown)).await;
    window.key(named(key::Named::Enter)).await;
    window.wait(Duration::from_millis(300)).await;
    assert!(window.app.chat().is_none(), "the one that was open stays where it was");
    let folder = |window: &Window| window.app.draft().unwrap().repository.as_ref().unwrap().path.clone();
    assert_eq!(folder(&window), place.folder("docs"));
    assert_eq!(window.app.selected_project(), Some(project.as_str()));
    assert!(on_card(&mut window, "docs").is_some(), "the name of the worktree");

    let options = open_menu(&mut window, Menu::Checkouts).await;
    assert_eq!(options.len(), 3, "a new one can also be in another folder: {options:?}");
    tell(&mut window, Event::Pick(Pick::Checkout(place.api()))).await;
    window.wait(Duration::from_millis(300)).await;
    assert_eq!(folder(&window), place.folder("api"));
    assert_eq!(window.app.selected_project(), Some(project.as_str()));
    assert!(on_card(&mut window, "Current checkout").is_some());
}

#[tokio::test(flavor = "multi_thread")]
async fn s11_the_branches_are_searched_and_changed_and_the_rest_of_the_app_knows() {
    let place = Place::new();
    let (mut window, project, thread) = place.open().await;
    let options = open_menu(&mut window, Menu::Branches).await;
    assert_eq!(options.len(), 4, "{options:?}");
    assert_eq!(options[3], "far | origin");
    assert!(options.contains(&"docs | In another worktree".to_owned()));
    window.write("ol").await;
    assert_eq!(window.app.details_options(), ["old"]);
    window.key(named(key::Named::Enter)).await;
    ready(&mut window, |window| window.app.chat().unwrap().conversation.branch.as_deref() == Some("old"))
        .await;
    rest(&mut window).await;
    assert_eq!(place.branch(), "old");
    assert!(on_card(&mut window, "old").is_some());
    let stored = place.core().list_conversations(Some(project)).await.unwrap();
    assert_eq!(stored.iter().find(|it| it.id == thread).unwrap().branch.as_deref(), Some("old"));

    // One of origin is followed, and one that is not there is created.
    tell(&mut window, Event::Pick(Pick::OriginBranch("far".into()))).await;
    ready(&mut window, |_| place.branch() == "far").await;
    assert_eq!(git(&place.api(), &["rev-parse", "--abbrev-ref", "far@{upstream}"]), "origin/far");
    window.wait(Duration::from_millis(300)).await;
    open_menu(&mut window, Menu::Branches).await;
    window.write("fix-login").await;
    assert_eq!(window.app.details_options(), ["Create branch \"fix-login\""]);
    window.key(named(key::Named::Enter)).await;
    ready(&mut window, |_| place.branch() == "fix-login").await;
    // Esc closes the menu, and a branch in another worktree cannot be chosen.
    window.wait(Duration::from_millis(300)).await;
    open_menu(&mut window, Menu::Branches).await;
    window.write("docs").await;
    window.key(named(key::Named::Enter)).await;
    assert_eq!(window.app.details_menu(), Some(Menu::Branches));
    window.key(named(key::Named::Escape)).await;
    assert_eq!(window.app.details_menu(), None);
    rest(&mut window).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn s11_git_says_why_it_refuses_and_nothing_is_lost() {
    let place = Place::new();
    let (mut window, ..) = place.open().await;
    fs::write(place.api().join("a.txt"), "mine").unwrap();
    tell(&mut window, Event::Pick(Pick::Branch("old".into()))).await;
    let refused = "Your local changes to the following files would be overwritten by checkout:\na.txt\n\
                   Please commit your changes or stash them before you switch branches.";
    ready(&mut window, |window| window.count(refused) == 1).await;
    assert_eq!(place.branch(), "main");
    assert_eq!(fs::read_to_string(place.api().join("a.txt")).unwrap(), "mine");
    assert_eq!(git(&place.api(), &["stash", "list"]), "");
    // The row goes back to the one it is on.
    assert!(on_card(&mut window, "main").is_some());
}

#[tokio::test(flavor = "multi_thread")]
async fn s11_the_branch_stays_while_an_agent_works_in_the_folder() {
    let place = Place::new();
    let (mut window, project, _) = place.open().await;
    let other = place.thread(Some(&project), Some("api")).await;
    claude::open(&mut window.app, &other).await;
    let work = start(&mut window.app, "go");
    assert_eq!(window.app.branch_block(), Some(AGENT_WORKING));
    open_menu(&mut window, Menu::Branches).await;
    assert_eq!(window.count(AGENT_WORKING), 1);
    window.write("old").await;
    window.key(named(key::Named::Enter)).await;
    assert_eq!(window.app.details_menu(), Some(Menu::Branches), "it is dimmed");
    // As if it had begun after the press.
    tell(&mut window, Event::Pick(Pick::Branch("old".into()))).await;
    window.wait(Duration::from_millis(200)).await;
    assert_eq!((place.branch(), window.count(AGENT_WORKING)), ("main".into(), 1));
    drop(work);
}

#[tokio::test(flavor = "multi_thread")]
async fn s11_a_folder_on_a_commit_shows_it_short() {
    let place = Place::new();
    git(&place.api(), &["switch", "-q", "--detach"]);
    let commit = git(&place.api(), &["rev-parse", "HEAD"]);
    let (mut window, ..) = place.open().await;
    assert!(on_card(&mut window, &format!("{} detached", &commit[..7])).is_some());
}

/// Gives what changed as the answer to the read that is on its way.
async fn count(window: &mut Window, folder: &str, added: u64, removed: u64) {
    drop(window.app.update(Message::Details(Event::Retry)));
    let totals = Totals { base: "origin/main".into(), added, removed };
    for number in 0..60 {
        let result = Ok(Some(totals.clone()));
        tell(window, Event::Counted { number, folder: folder.to_owned(), result }).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn s11_what_changed_is_a_row_that_opens_the_diff() {
    let place = Place::new();
    let (mut window, ..) = place.open().await;
    let api = place.folder("api");
    count(&mut window, &api, 2072, 132).await;
    rest(&mut window).await;
    let [added, removed] = counts::labels(2072, 132);
    assert_eq!((added.as_str(), removed.as_str()), ("+2,072", "\u{2212}132"));
    assert!(on_card(&mut window, "Changes").is_some());
    assert_eq!(on_card(&mut window, "vs. origin/main"), None, "cut to leave them room");
    let row = window.visible(id("details-changes")).expect("its row");

    // They roll to the next ones, and rest.
    count(&mut window, &api, 5, 0).await;
    rest(&mut window).await;
    assert!(on_card(&mut window, "vs. origin/main").is_some());
    // A late answer changes nothing.
    let late = Totals { base: "late".into(), added: 1, removed: 1 };
    tell(&mut window, Event::Counted { number: 1, folder: api, result: Ok(Some(late)) }).await;
    assert_eq!(window.count("vs. late"), 0);
    window.click(row.center()).await;
    assert!(matches!(window.app.side_tab(), Some((_, talo_app::side_panel::Kind::Diff))));
}

#[tokio::test(flavor = "multi_thread")]
async fn s11_what_was_read_stays_until_the_next_answer_and_late_ones_do_not_count() {
    let place = Place::new();
    let (mut window, ..) = place.open().await;
    let folder = place.folder("api");
    let late = |number| Event::Read { number, folder: folder.clone(), result: Err(Fault::Gone) };
    for number in 0..60 {
        tell(&mut window, late(number)).await;
    }
    assert_eq!(window.count(FOLDER_GONE), 0);
    drop(window.app.update(Message::Details(Event::Retry)));
    assert!(on_card(&mut window, "main").is_some() && on_card(&mut window, "Current checkout").is_some());
    // Git was busy: what it said before is better than an error.
    for number in 0..60 {
        let result = Err(Fault::Git("busy".into()));
        tell(&mut window, Event::Read { number, folder: folder.clone(), result }).await;
    }
    assert_eq!((window.count("busy"), on_card(&mut window, "main").is_some()), (0, true));
}

#[tokio::test(flavor = "multi_thread")]
async fn s11_a_folder_that_is_gone_says_so_and_is_read_again() {
    let place = Place::new();
    let thread = place.thread(None, Some("docs")).await;
    let moved = place.root.join("moved");
    fs::rename(place.root.join("docs"), &moved).unwrap();
    let mut window = place.window().await;
    window.send(Message::Open(thread)).await;
    show(&mut window).await;
    ready(&mut window, |window| window.count(FOLDER_GONE) >= 1).await;
    assert!(window.visible(id("details-branch")).is_none());
    fs::rename(&moved, place.root.join("docs")).unwrap();
    window.press(RETRY).await;
    ready(&mut window, |window| window.visible(id("details-branch")).is_some()).await;
    // Without a project there is nowhere to keep scripts.
    assert_eq!(window.count(ADD_SCRIPT), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn s11_without_a_repository_it_says_so_and_a_new_thread_chooses_one() {
    let place = Place::new();
    let thread = place.thread(None, None).await;
    let mut window = place.window().await;
    show(&mut window).await;
    let choose = window.visible(talo_app::CHOOSE_REPOSITORY);
    assert!(choose.is_some() && window.visible(id("details-branch")).is_none());
    window.send(Message::Open(thread)).await;
    rest(&mut window).await;
    assert!(on_card(&mut window, NO_REPOSITORY).is_some() && on_card(&mut window, "Test Laptop").is_some());
}

/// The api of [`Place`], as if its origin were on GitHub. Nothing is asked to it.
fn on_github(place: &Place) {
    git(&place.api(), &["remote", "set-url", "origin", "git@github.com:acme/Talo.git"]);
}

/// A new thread in `folder`, with the row over its message field read.
async fn new_thread(place: &Place, folder: &str) -> Window {
    let mut window = place.window().await;
    window.send(Message::FolderPicked(Some(place.root.join(folder)))).await;
    ready(&mut window, |window| window.visible(id("place-name")).is_some()).await;
    window
}

#[tokio::test(flavor = "multi_thread")]
async fn s14_the_branch_and_the_repository_are_at_the_ends_of_a_row_over_the_field() {
    let place = Place::new();
    on_github(&place);
    let mut window = new_thread(&place, "api").await;
    // Without the card, too.
    assert!(!window.app.details_visible());
    ready(&mut window, |window| on_place(window, "Talo").is_some()).await;
    let field = window.visible(id("composer")).unwrap();
    let branch = on_place(&mut window, "main").unwrap();
    let name = on_place(&mut window, "Talo").unwrap();
    assert!(branch.x - field.x < 48.0 && branch.y + branch.height <= field.y, "{branch:?} {field:?}");
    let right = |it: Rectangle| it.x + it.width;
    let leave = window.visible(id("remove-repository")).unwrap();
    assert!((right(field) - right(leave)).abs() < 1.0 && leave.x - right(name) < 16.0, "{name:?} {field:?}");
    assert_eq!(name.center_y(), branch.center_y());
    assert!(!window.moves());
}

#[tokio::test(flavor = "multi_thread")]
async fn s14_a_repository_out_of_github_has_the_name_of_its_main_folder() {
    let place = Place::new();
    let mut window = new_thread(&place, "docs").await;
    ready(&mut window, |window| on_place(window, "api").is_some()).await;
    assert!(on_place(&mut window, "docs").is_some(), "its branch");
}

#[tokio::test(flavor = "multi_thread")]
async fn s14_the_row_goes_under_the_field_as_the_first_message_is_sent() {
    let place = Place::new();
    let project = place.project().await;
    let thread = place.thread(Some(&project), Some("api")).await;
    let mut window = new_thread(&place, "api").await;
    let paste = text_editor::Edit::Paste(std::sync::Arc::new("go".to_owned()));
    window.send(Message::Edit(text_editor::Action::Edit(paste))).await;
    let mut sending = outputs(window.app.update(Message::Send));
    let created = window.next(&mut sending).await.expect("it is created");
    let run = outputs(window.app.update(created));
    assert!(window.app.chat().is_some());
    assert!(window.moves(), "the field and the row are on their way");
    // Its agent is at work, so something moves from here on.
    window.wait(Duration::from_millis(500)).await;
    assert!(window.visible(id("composer")).is_some());
    assert!(window.visible(id("place")).is_none());
    drop(run);
    // Nor is it in one that was there.
    window.send(Message::Open(thread)).await;
    assert!(window.visible(id("place")).is_none());
}

#[tokio::test(flavor = "multi_thread")]
async fn s11_the_messages_and_the_field_go_aside_for_the_card() {
    let place = Place::new();
    let project = place.project().await;
    let thread = place.thread(Some(&project), Some("api")).await;
    let mut window = place.window().await;
    window.send(Message::Open(thread)).await;
    rest(&mut window).await;
    let whole = window.visible(id("composer")).unwrap();
    for sidebar in [true, false] {
        if !sidebar {
            window.send(Message::ToggleSidebar).await;
        }
        for shown in [true, false] {
            window.press(id("details-toggle")).await;
            assert!(window.moves(), "with the card");
            rest(&mut window).await;
            let field = window.visible(id("composer")).unwrap();
            if let Some(card) = card(&mut window) {
                assert!(shown && field.x + field.width + 16.0 <= card.x + 0.5, "{field:?} {card:?}");
                assert!(field.width >= 380.0);
            } else {
                assert!(!shown);
                assert_eq!(field.width, whole.width, "it is back");
            }
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn s14_its_menu_changes_the_branch_and_says_why_it_cannot() {
    let place = Place::new();
    let mut window = new_thread(&place, "api").await;
    window.press(id("place-branch")).await;
    assert_eq!(window.app.details_menu(), Some(Menu::Branches));
    window.wait(Duration::from_millis(300)).await;
    let menu = window.visible(id("menu")).unwrap();
    let row = window.visible(id("place")).unwrap();
    assert!(menu.y + menu.height <= row.y + 1.0, "{menu:?} is over {row:?}");
    window.write("old").await;
    window.key(named(key::Named::Enter)).await;
    // It says where it goes at once.
    ready(&mut window, |_| place.branch() == "old").await;
    assert!(on_place(&mut window, "old").is_some());
    window.wait(Duration::from_millis(300)).await;

    git(&place.api(), &["switch", "-q", "main"]);
    fs::write(place.api().join("a.txt"), "mine").unwrap();
    window.press(id("place-branch")).await;
    ready(&mut window, |window| on_place(window, "main").is_some()).await;
    window.write("old").await;
    window.key(named(key::Named::Enter)).await;
    let refused = "Your local changes to the following files would be overwritten by checkout:\na.txt\n\
                   Please commit your changes or stash them before you switch branches.";
    ready(&mut window, |window| window.count(refused) == 1).await;
    assert_eq!(place.branch(), "main");
    assert_eq!(fs::read_to_string(place.api().join("a.txt")).unwrap(), "mine");
}

#[tokio::test(flavor = "multi_thread")]
async fn s14_a_new_thread_chooses_its_repository_there_and_leaves_it() {
    let place = Place::new();
    on_github(&place);
    let mut window = place.window().await;
    let choose = on_place(&mut window, "Choose repository").unwrap();
    let field = window.visible(id("composer")).unwrap();
    assert!(choose.y + choose.height <= field.y && choose.x - field.x < 48.0);
    window.send(Message::FolderPicked(Some(place.api()))).await;
    ready(&mut window, |window| on_place(window, "Talo").is_some()).await;
    assert!(on_place(&mut window, "main").is_some());
    window.press(id("remove-repository")).await;
    assert!(on_place(&mut window, "Choose repository").is_some());
    assert!(on_place(&mut window, "Talo").is_none());
}
