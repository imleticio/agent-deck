//! HU #38: projects are folders, on screen. With real repositories, and events given by hand to runs
//! that were never started. The folder picker is macOS's: what it answers is given by hand too.

mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use common::boot;
use common::claude::{fake, open, outputs, send, start};
use common::window::Window;
use iced::futures::StreamExt;
use iced::keyboard::{self, Key, Location, Modifiers, key};
use iced::{Point, Size, mouse};
use iced_test::selector::id;
use talo_app::projects::{CHOOSE_FOLDER_HERE, Control, Event, Pick, REMOVE_HERE, already_added, missing_folders, not_a_repository};
use talo_app::{App, Message, repository_label, shortcut};
use talo_core::Core;
use talo_core::models::Conversation;
use tempfile::{TempDir, tempdir};

const SIZE: Size = Size::new(1100.0, 700.0);

fn git(folder: &Path, args: &[&str]) {
    let output = Command::new("git")
        .args(["-c", "user.name=Talo", "-c", "user.email=talo@example.com"])
        .args(["-c", "commit.gpgsign=false"])
        .args(args)
        .current_dir(folder)
        .output()
        .unwrap();
    assert!(output.status.success(), "git {args:?}");
}

fn repository(path: &Path) {
    fs::create_dir_all(path).unwrap();
    git(path, &["init", "-q", "-b", "main"]);
    git(path, &["commit", "-q", "--allow-empty", "-m", "first"]);
}

/// The repositories `dev/api`, with the worktree `dev/docs`, and `dev/web`.
struct Place {
    dir: TempDir,
    root: PathBuf,
}

impl Place {
    fn new() -> Self {
        fake();
        let dir = tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        repository(&root.join("dev/api"));
        repository(&root.join("dev/web"));
        git(
            &root.join("dev/api"),
            &["worktree", "add", "-q", "../docs", "-b", "docs"],
        );
        fs::create_dir(root.join("Downloads")).unwrap();
        Self { dir, root }
    }

    fn folder(&self, folder: &str) -> String {
        self.root.join(folder).to_str().unwrap().to_owned()
    }

    fn data(&self) -> PathBuf {
        self.dir.path().join("data")
    }

    fn core(&self) -> Core {
        Core::initialize(self.data()).unwrap()
    }

    async fn boot(&self) -> App {
        boot(self.data()).await
    }

    async fn thread(&self, title: &str, folder: Option<&str>) -> String {
        let folder = folder.map(|folder| self.folder(folder));
        let thread = self
            .core()
            .create_conversation(None, title.into(), folder)
            .await;
        thread.unwrap().id
    }

    /// Adds a project with the picker.
    async fn add(&self, app: &mut App, folder: &str) {
        picked(app, None, Some(self.root.join(folder))).await;
    }
}

async fn tell(app: &mut App, event: Event) {
    send(app, Message::Projects(event)).await;
}

async fn picked(app: &mut App, project: Option<String>, folder: Option<PathBuf>) {
    tell(app, Event::Picked { project, folder }).await;
}

/// Each project with its threads, then the threads without one.
fn listed(app: &App) -> Vec<String> {
    let titles = |threads: &[Conversation]| {
        let titles: Vec<_> = threads.iter().map(|thread| thread.title.clone()).collect();
        titles.join(", ")
    };
    let sidebar = app.sidebar();
    let projects = sidebar.projects.iter();
    let line = |name: &str, threads: &[Conversation]| format!("{name}: {}", titles(threads));
    projects
        .map(|entry| line(&entry.project.name, &entry.conversations))
        .chain([line("-", &sidebar.unassigned)])
        .collect()
}

fn id_of(app: &App, name: &str) -> String {
    let mut projects = app.sidebar().projects.iter();
    let entry = projects.find(|entry| entry.project.name == name);
    entry.expect("the project is listed").project.id.clone()
}

/// Looks for the folders of the projects, as the window does while it is open.
async fn look(app: &mut App) {
    let missing = Box::pin(missing_folders(&app.project_folders()))
        .next()
        .await;
    send(app, missing.expect("it says it once at first")).await;
}

fn press_o(modifiers: Modifiers) -> keyboard::Event {
    keyboard::Event::KeyPressed {
        key: Key::Character("o".into()),
        modified_key: Key::Character("o".into()),
        physical_key: key::Physical::Code(key::Code::KeyO),
        location: Location::Standard,
        modifiers,
        text: None,
        repeat: false,
    }
}

fn named(key: key::Named) -> keyboard::Event {
    keyboard::Event::KeyPressed {
        key: Key::Named(key),
        modified_key: Key::Named(key),
        physical_key: key::Physical::Unidentified(key::NativeCode::Unidentified),
        location: Location::Standard,
        modifiers: Modifiers::empty(),
        text: None,
        repeat: false,
    }
}

#[tokio::test]
async fn ca1_a_folder_becomes_a_project_that_is_there_after_a_restart() {
    assert!(matches!(
        shortcut(press_o(Modifiers::COMMAND)),
        Some(Message::Projects(Event::Add))
    ));
    assert!(shortcut(press_o(Modifiers::COMMAND | Modifiers::SHIFT)).is_none());
    for chosen in ["dev/api", "dev/api/src", "dev/docs"] {
        let place = Place::new();
        fs::create_dir(place.root.join("dev/api/src")).unwrap();
        let mut app = place.boot().await;
        place.add(&mut app, chosen).await;
        assert_eq!(listed(&app), ["api: ", "-: "], "{chosen}");
        let root = app.sidebar().projects[0].project.root_path.clone();
        assert_eq!(root, Some(place.folder("dev/api")), "{chosen}");
        // It is the one of the new thread on screen.
        assert_eq!(
            app.question().unwrap(),
            "What do you want to work on in api?"
        );
        let label = repository_label(&place.folder("dev/api"), Some("main"));
        assert_eq!(app.repository_label().unwrap(), label);
        assert_eq!(app.notice(), None);
        assert_eq!(listed(&place.boot().await), ["api: ", "-: "]);
    }
}

#[tokio::test]
async fn ca1_the_picker_opens_once_and_cancelling_it_changes_nothing() {
    let place = Place::new();
    let mut app = place.boot().await;
    let mut window = Window::open(app, SIZE).await;
    assert!(window.visible("Add project…").is_some());
    app = window.app;
    // Its task is the picker itself.
    assert_eq!(app.update(Message::Projects(Event::Add)).units(), 1);
    assert_eq!(app.update(Message::Projects(Event::Add)).units(), 0);
    picked(&mut app, None, None).await;
    assert_eq!(listed(&app), ["-: "]);
    assert_eq!(app.notice(), None);
    assert_eq!(app.update(Message::Projects(Event::Add)).units(), 1);
}

#[tokio::test]
async fn ca2_what_is_not_a_repository_or_is_already_there_is_said() {
    let place = Place::new();
    let mut app = place.boot().await;
    place.add(&mut app, "Downloads").await;
    let folder = place.folder("Downloads");
    assert_eq!(
        app.notice().unwrap(),
        format!("Not a Git repository: {folder}")
    );
    assert_eq!(app.notice().unwrap(), not_a_repository(Path::new(&folder)));
    assert_eq!(listed(&app), ["-: "]);

    place.add(&mut app, "dev/api").await;
    place.add(&mut app, "dev/web").await;
    let api = id_of(&app, "api");
    assert_ne!(app.selected_project(), Some(api.as_str()));
    send(&mut app, Message::OpenSettings).await;
    place.add(&mut app, "dev/docs").await;
    let root = place.folder("dev/api");
    assert_eq!(
        app.notice().unwrap(),
        format!("Project already added: {root}")
    );
    assert_eq!(app.notice().unwrap(), already_added(&root));
    assert_eq!(app.selected_project(), Some(api.as_str()));
    assert_eq!(
        app.question().unwrap(),
        "What do you want to work on in api?"
    );
    assert_eq!(app.sidebar().projects.len(), 2);
    let mut window = Window::open(app, SIZE).await;
    assert!(window.visible(already_added(&root).as_str()).is_some());
}

#[tokio::test]
async fn ca3_the_threads_of_its_folders_are_its_own_at_once() {
    let place = Place::new();
    let login = place.thread("Fix login", Some("dev/api")).await;
    place.thread("Docs", Some("dev/docs")).await;
    place.thread("api", Some("dev/web")).await;
    place.thread("Loose", None).await;
    let mut app = place.boot().await;
    open(&mut app, &login).await;
    place.add(&mut app, "dev/api").await;
    assert_eq!(listed(&app), ["api: Fix login, Docs", "-: api, Loose"]);
    let project = app.chat().unwrap().conversation.project_id.clone();
    assert_eq!(project, Some(id_of(&app, "api")));
}

#[tokio::test]
async fn a_list_read_before_the_change_is_read_again() {
    let place = Place::new();
    place.thread("Fix login", Some("dev/api")).await;
    let mut app = place.boot().await;
    let before = app.sidebar().clone();
    place.add(&mut app, "dev/api").await;
    let with = app.sidebar().clone();
    send(&mut app, Message::SidebarLoaded(Ok(before))).await;
    assert_eq!(listed(&app), ["api: Fix login", "-: "]);
    let api = id_of(&app, "api");
    tell(&mut app, Event::Remove(api)).await;
    send(&mut app, Message::SidebarLoaded(Ok(with))).await;
    assert_eq!(listed(&app), ["-: Fix login"]);
}

#[tokio::test]
async fn ca4_an_old_project_says_so_until_a_folder_is_chosen() {
    let place = Place::new();
    let core = place.core();
    let old = core.create_project("My API".into(), None).await.unwrap().id;
    core.create_conversation(Some(old.clone()), "Old one".into(), None)
        .await
        .unwrap();
    drop(core);
    place.thread("Fix login", Some("dev/api")).await;
    let app = place.boot().await;
    let mut window = Window::open(app, SIZE).await;
    assert!(window.visible("My API").is_some());
    assert!(window.visible("No folder").is_some());
    assert!(window.visible(id(CHOOSE_FOLDER_HERE)).is_some());
    let mut app = window.app;
    assert_eq!(
        app.update(Message::Projects(Event::ChooseFolder(old.clone())))
            .units(),
        1
    );

    picked(
        &mut app,
        Some(old.clone()),
        Some(place.root.join("Downloads")),
    )
    .await;
    let folder = place.folder("Downloads");
    assert_eq!(
        app.notice().unwrap(),
        format!("Not a Git repository: {folder}")
    );
    picked(
        &mut app,
        Some(old.clone()),
        Some(place.root.join("dev/docs")),
    )
    .await;
    assert_eq!(app.notice(), None);
    assert_eq!(listed(&app), ["My API: Old one, Fix login", "-: "]);
    let mut window = Window::open(app, SIZE).await;
    assert!(window.visible("No folder").is_none());
    assert!(window.visible(id(CHOOSE_FOLDER_HERE)).is_none());
}

#[tokio::test]
async fn ca5_the_row_says_the_project_and_the_headline_chooses_it() {
    let place = Place::new();
    place.thread("Docs", Some("dev/docs")).await;
    place.thread("Alone", Some("dev/web")).await;
    let mut app = place.boot().await;
    place.add(&mut app, "dev/api").await;
    let rows = app.threads().active;
    let places: Vec<_> = rows.iter().map(|row| row.place.clone()).collect();
    assert_eq!(places, ["web · main", "api · docs"]);

    place.add(&mut app, "dev/web").await;
    assert_eq!(
        app.question().unwrap(),
        "What do you want to work on in web?"
    );
    let mut window = Window::open(app, SIZE).await;
    // The name is at the end of the question.
    let question = window.visible(iced_test::selector::id("question")).unwrap();
    let name = Point::new(question.x + question.width - 30.0, question.center_y());
    window
        .mouse(name, mouse::Event::ButtonPressed(mouse::Button::Left))
        .await;
    window.click(name).await;
    assert_eq!(window.app.project_menu(), Some(Control::Draft));
    assert_eq!(window.app.project_options(), ["api", "web", "Add project…"]);
    // With the keyboard: the one in use is marked.
    window.key(named(key::Named::ArrowUp)).await;
    window.key(named(key::Named::Enter)).await;
    assert_eq!(window.app.project_menu(), None);
    let mut app = window.app;
    assert_eq!(
        app.question().unwrap(),
        "What do you want to work on in api?"
    );

    let mut run = start(&mut app, "hello");
    while app.chat().is_none() {
        let created = run.next().await.expect("the thread is created");
        send(&mut app, created).await;
    }
    let thread = &app.chat().unwrap().conversation;
    assert_eq!(thread.project_id, Some(id_of(&app, "api")));
    assert_eq!(thread.repository_path, Some(place.folder("dev/api")));
}

#[tokio::test]
async fn ca5_the_folder_and_the_project_of_a_new_thread_never_disagree() {
    let place = Place::new();
    let thread = place.thread("Web", Some("dev/web")).await;
    let mut app = place.boot().await;
    place.add(&mut app, "dev/api").await;
    let api = id_of(&app, "api");
    // A folder of another repository is in no project.
    send(
        &mut app,
        Message::FolderPicked(Some(place.root.join("dev/web"))),
    )
    .await;
    assert_eq!(app.selected_project(), None);
    assert_eq!(
        app.question().unwrap(),
        "What do you want to work on in web?"
    );
    // Another checkout of the project is in it.
    send(
        &mut app,
        Message::FolderPicked(Some(place.root.join("dev/docs"))),
    )
    .await;
    assert_eq!(app.selected_project(), Some(api.as_str()));
    assert_eq!(
        app.question().unwrap(),
        "What do you want to work on in api?"
    );
    assert!(
        app.repository_label()
            .unwrap()
            .ends_with("/dev/docs · docs")
    );
    // Also after another thread was open, with text kept in the new one.
    common::claude::type_text(&mut app, "hello");
    open(&mut app, &thread).await;
    assert_eq!(app.selected_project(), None);
    send(&mut app, Message::NewConversation).await;
    assert_eq!(app.selected_project(), Some(api.as_str()));
    // Without a folder it is in none, and `Choose project` is there.
    send(&mut app, Message::ClearRepository).await;
    assert_eq!(app.selected_project(), None);
    assert_eq!(app.question().unwrap(), "What do you want to work on?");
    let mut window = Window::open(app, SIZE).await;
    window.press("Choose project").await;
    assert_eq!(window.app.project_options(), ["api", "Add project…"]);
}

/// Whose the folder is comes a little later: a message sent before is in its project too.
#[tokio::test]
async fn ca5_a_message_sent_right_after_choosing_a_folder_is_in_its_project() {
    let place = Place::new();
    let mut app = place.boot().await;
    place.add(&mut app, "dev/api").await;
    let api = id_of(&app, "api");
    send(&mut app, Message::ClearRepository).await;
    assert_eq!(app.selected_project(), None);
    let docs = Some(place.root.join("dev/docs"));
    let mut chosen = outputs(app.update(Message::FolderPicked(docs)));
    let resolved = chosen.next().await.unwrap();
    // It is still being asked.
    let asked = outputs(app.update(resolved));
    assert_eq!(app.selected_project(), None);
    let created = start(&mut app, "hello").next().await.unwrap();
    let Message::ConversationCreated(Ok(thread)) = created else {
        panic!("{created:?}");
    };
    assert_eq!(thread.project_id.as_deref(), Some(api.as_str()));
    drop(asked);

    // One of no project goes on without it.
    let thread = place.thread("Web", Some("dev/web")).await;
    let stored = place.core().get_conversation(thread).await.unwrap();
    assert_eq!(stored.project_id, None);
}

#[tokio::test]
async fn ca6_the_filter_lists_the_threads_of_a_project_and_new_ones_are_proposed_there() {
    let place = Place::new();
    for (title, folder) in [
        ("One", "dev/api"),
        ("Two", "dev/docs"),
        ("Three", "dev/web"),
    ] {
        place.thread(title, Some(folder)).await;
    }
    let mut app = place.boot().await;
    place.add(&mut app, "dev/api").await;
    place.add(&mut app, "dev/web").await;
    let web = id_of(&app, "web");
    let core = place.core();
    let empty = core.create_project("empty".into(), None).await.unwrap().id;
    let mut app = place.boot().await;
    common::claude::by_section(&mut app).await;
    let settle = app.threads().active[0].conversation.id.clone();
    let settled = talo_app::organize::Event::Settle(settle);
    let _ = app.update(Message::Organize(settled));
    let mut window = Window::open(app, SIZE).await;
    assert!(window.visible("All projects").is_some());
    assert!(window.visible("Active 2").is_some());
    assert!(window.visible("Settled 1").is_some());

    window.press("All projects").await;
    assert_eq!(
        window.app.project_options(),
        [
            "All projects",
            "api",
            "web",
            "empty | No folder",
            "Add project…"
        ]
    );
    let api = id_of(&window.app, "api");
    window
        .send(Message::Projects(Event::Pick(Pick::Project(api.clone()))))
        .await;
    assert_eq!(window.app.project_filter(), Some(api.as_str()));
    assert!(window.visible("Active 2").is_some());
    assert!(window.visible("Settled 1").is_none());
    assert!(window.visible("Three").is_none());
    window.wait(Duration::from_secs(1)).await;
    let label = repository_label(&place.folder("dev/api"), Some("main"));
    assert_eq!(window.app.repository_label().unwrap(), label);

    window
        .send(Message::Projects(Event::Toggle(Control::Filter)))
        .await;
    window
        .send(Message::Projects(Event::Pick(Pick::Project(web))))
        .await;
    assert_eq!(
        window.app.question().unwrap(),
        "What do you want to work on in web?"
    );
    assert!(window.visible("Settled 1").is_some());
    assert!(window.visible("Active 2").is_none());
    window
        .send(Message::Projects(Event::Toggle(Control::Filter)))
        .await;
    window
        .send(Message::Projects(Event::Pick(Pick::Project(empty.clone()))))
        .await;
    assert!(window.visible("No threads in this project").is_some());

    // Without its project there is no filter.
    window.send(Message::Projects(Event::Remove(empty))).await;
    assert_eq!(window.app.project_filter(), None);
    assert!(window.visible("Active 2").is_some());
}

#[tokio::test]
async fn ca7_removing_a_project_asks_only_with_agents_running() {
    let place = Place::new();
    let mut ids = Vec::new();
    for title in ["One", "Two"] {
        ids.push(place.thread(title, Some("dev/api")).await);
    }
    let mut app = place.boot().await;
    place.add(&mut app, "dev/api").await;
    place.add(&mut app, "dev/web").await;
    let api = id_of(&app, "api");
    // Nobody runs in this one.
    let web = id_of(&app, "web");
    tell(&mut app, Event::Remove(web)).await;
    assert_eq!(listed(&app), ["api: One, Two", "-: "]);

    let mut runs = Vec::new();
    for id in &ids {
        open(&mut app, id).await;
        runs.push(start(&mut app, "hello"));
    }
    tell(&mut app, Event::Remove(api.clone())).await;
    let question =
        "2 agents are running in this project. Remove it anyway? The agents keep running.";
    assert_eq!(app.removal_question().as_deref(), Some(question));
    let mut window = Window::open(app, SIZE).await;
    assert!(window.visible(question).is_some());
    window.press("Cancel").await;
    assert_eq!(window.app.removal_question(), None);
    window
        .send(Message::Projects(Event::Remove(api.clone())))
        .await;
    window.key(named(key::Named::Escape)).await;
    assert_eq!(window.app.removal_question(), None);
    assert!(window.app.is_running());
    assert_eq!(listed(&window.app), ["api: One, Two", "-: "]);

    window.send(Message::Projects(Event::Remove(api))).await;
    window.press("Remove").await;
    let app = window.app;
    assert_eq!(listed(&app), ["-: One, Two"]);
    assert!(app.is_running(), "the agents keep running");
    let thread = &app.chat().unwrap().conversation;
    assert_eq!(
        (thread.project_id.as_ref(), app.selected_project()),
        (None, None)
    );
    assert_eq!(thread.repository_path, Some(place.folder("dev/api")));
    assert!(place.root.join("dev/api/.git").is_dir());
}

#[tokio::test]
async fn ca7_removing_a_project_with_scripts_asks_first() {
    let place = Place::new();
    let mut app = place.boot().await;
    place.add(&mut app, "dev/api").await;
    let api = id_of(&app, "api");
    let core = place.core();
    for name in ["Test", "Build"] {
        core.add_project_script(api.clone(), name.into(), "true".into()).await.unwrap();
    }
    tell(&mut app, Event::Remove(api.clone())).await;
    let question = "Remove this project? Its 2 scripts are deleted.";
    assert_eq!(app.removal_question().as_deref(), Some(question));
    tell(&mut app, Event::CancelRemove).await;
    assert_eq!(core.project_scripts(api.clone()).await.unwrap().len(), 2);
    tell(&mut app, Event::Remove(api)).await;
    tell(&mut app, Event::ConfirmRemove).await;
    assert_eq!(listed(&app), ["-: "]);
}

#[test]
fn ca7_one_agent_is_said_in_singular() {
    let question = "1 agent is running in this project. Remove it anyway? The agent keeps running.";
    assert_eq!(talo_app::projects::removal(1, 0), question);
    let with_script = format!("{question} Its script is deleted.");
    assert_eq!(talo_app::projects::removal(1, 1), with_script);
}

#[tokio::test]
async fn ca8_a_folder_that_is_gone_and_comes_back() {
    let place = Place::new();
    let thread = place.thread("One", Some("dev/api")).await;
    let mut app = place.boot().await;
    place.add(&mut app, "dev/api").await;
    let api = id_of(&app, "api");
    look(&mut app).await;
    let away = place.root.join("away");
    fs::rename(place.root.join("dev/api"), &away).unwrap();
    look(&mut app).await;

    // Its thread is read, and new ones are not there.
    open(&mut app, &thread).await;
    assert_eq!(app.chat().unwrap().error, None);
    send(&mut app, Message::NewConversation).await;
    assert_eq!(app.selected_project(), None);
    assert_eq!(app.question().unwrap(), "What do you want to work on?");
    send(&mut app, Message::SelectProject(Some(api.clone()))).await;
    assert_eq!(app.selected_project(), None);
    let mut window = Window::open(app, SIZE).await;
    assert!(window.visible("Folder not found").is_some());
    assert!(window.visible(id(REMOVE_HERE)).is_some());
    window.press("Choose project").await;
    assert_eq!(
        window.app.project_options(),
        ["api | Folder not found", "Add project…"]
    );
    window.key(named(key::Named::Enter)).await;
    assert_eq!(window.app.selected_project(), None);

    let mut app = window.app;
    fs::rename(&away, place.root.join("dev/api")).unwrap();
    look(&mut app).await;
    send(&mut app, Message::SelectProject(Some(api.clone()))).await;
    assert_eq!(app.selected_project(), Some(api.as_str()));
    assert_eq!(
        app.question().unwrap(),
        "What do you want to work on in api?"
    );
    let mut window = Window::open(app, SIZE).await;
    assert!(window.visible("Folder not found").is_none());
}

#[tokio::test]
async fn ca8_the_change_of_a_folder_is_said_once_and_without_asking() {
    let place = Place::new();
    let mut app = place.boot().await;
    place.add(&mut app, "dev/api").await;
    place.add(&mut app, "dev/web").await;
    let mut looks = Box::pin(missing_folders(&app.project_folders()));
    let missing = |message: Option<Message>| match message {
        Some(Message::Projects(Event::Missing(missing))) => missing.len(),
        other => panic!("{other:?}"),
    };
    assert_eq!(missing(looks.next().await), 0);
    fs::remove_dir_all(place.root.join("dev/web")).unwrap();
    // Nothing is said while nothing changes: the next one is the change.
    assert_eq!(missing(looks.next().await), 1);
}
