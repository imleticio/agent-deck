//! HU #7: the threads by project and worktree. With real repositories, what the subscriptions of the
//! window would tell pulled from the same streams, and events given by hand to runs never started.

mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use common::boot;
use common::claude::{fake, open, send, start, type_text};
use common::window::Window;
use iced::futures::{Stream, StreamExt};
use iced::{Size, widget::Id};
use iced_test::Simulator;
use talo_app::by_project::{
    Event, Group, Node, changed, folders, here_id, listed, more_worktrees, new_thread_in, plus_id,
};
use talo_app::projects::{self, missing_folders};
use talo_app::ring::Ring;
use talo_app::{App, Message, Screen};
use talo_core::Core;
use talo_core::agents::AgentEvent;
use talo_core::services::agent::AgentNotification;
use talo_core::services::thread_state::State;
use tempfile::{TempDir, tempdir};

const SIZE: Size = Size::new(1100.0, 900.0);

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
    git(path, &["commit", "-q", "--allow-empty", "-m", "first"]);
}

/// The issue's example: `dev/api` with the worktrees `fix-login`, inside it, and `docs-v2`; `dev/web`;
/// and `dev/old-repo`, whose folder is gone.
struct Place {
    _dir: TempDir,
    root: PathBuf,
}

const LOGIN: &str = "dev/api/trees/login";
const DOCS: &str = "dev/docs";

impl Place {
    fn new() -> Self {
        fake();
        let dir = tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        for name in ["api", "web", "old-repo"] {
            repository(&root.join("dev").join(name));
        }
        let place = Self { _dir: dir, root };
        place.worktree(LOGIN, "fix-login");
        place.worktree(DOCS, "docs-v2");
        // The worktree inside is not a change of the one around.
        fs::write(place.root.join("dev/api/.git/info/exclude"), "trees\n").unwrap();
        place
    }

    fn worktree(&self, folder: &str, branch: &str) {
        let folder = self.folder(folder);
        git(
            &self.root.join("dev/api"),
            &["worktree", "add", "-q", &folder, "-b", branch],
        );
    }

    fn folder(&self, folder: &str) -> String {
        self.root.join(folder).to_str().unwrap().to_owned()
    }

    fn change(&self, folder: &str, files: usize) {
        for file in 0..files {
            fs::write(self.root.join(folder).join(format!("{file}.txt")), "new").unwrap();
        }
    }

    fn data(&self) -> PathBuf {
        self.root.join("data")
    }

    fn core(&self) -> Core {
        Core::initialize(self.data()).unwrap()
    }

    /// A project of each folder, its ids.
    async fn projects(&self, folders: &[&str]) -> Vec<String> {
        let core = self.core();
        let mut ids = Vec::new();
        for folder in folders {
            match core.add_project(self.root.join(folder)).await.unwrap() {
                talo_core::models::ProjectFolder::Added(project) => ids.push(project.id),
                existing => panic!("{existing:?}"),
            }
        }
        ids
    }

    async fn thread(&self, project: Option<&str>, title: &str, folder: Option<&str>) -> String {
        let folder = folder.map(|folder| self.folder(folder));
        let project = project.map(str::to_owned);
        let thread = self
            .core()
            .create_conversation(project, title.into(), folder)
            .await;
        thread.unwrap().id
    }
}

async fn tell(app: &mut App, event: Event) {
    send(app, Message::ByProject(event)).await;
}

async fn fold(app: &mut App, node: Node) {
    tell(app, Event::Fold(node)).await;
}

/// What a subscription tells first.
async fn first(stream: impl Stream<Item = Message>) -> Message {
    Box::pin(stream)
        .next()
        .await
        .expect("it tells something at first")
}

/// Looks once at everything the window would be looking at.
async fn look(app: &mut App) {
    let missing = first(missing_folders(&app.project_folders())).await;
    send(app, missing).await;
    for project in app.listed_projects() {
        send(app, first(listed(&project)).await).await;
    }
    for worktree in app.counted_worktrees() {
        send(app, first(changed(&worktree)).await).await;
    }
    send(app, first(folders(&app.thread_folders())).await).await;
}

fn titles(group: &Group<'_>) -> String {
    let titles = group
        .threads
        .iter()
        .map(|row| row.conversation.title.as_str());
    titles.collect::<Vec<_>>().join(", ")
}

/// The tree in lines: `api 3`, `  fix-login ● 3: Refactor auth`, `web 1 Failed` if it is folded.
fn tree(app: &App) -> Vec<String> {
    let mut lines = Vec::new();
    for branch in app.tree() {
        let name = branch.project.map_or("No project", |project| &project.name);
        let problem = branch
            .project
            .and_then(|project| app.folder_problem(project));
        let problem = problem
            .map(|problem| format!(" {problem}"))
            .unwrap_or_default();
        if branch.folded {
            let urgent = branch.urgent().map(|(_, label)| format!(" {label}"));
            lines.push(format!(
                "{name}{problem} {}{}",
                branch.count(),
                urgent.unwrap_or_default()
            ));
            continue;
        }
        lines.push(format!("{name}{problem}"));
        for group in &branch.groups {
            let Some(heading) = &group.heading else {
                lines.push(format!("  {}", titles(group)));
                continue;
            };
            let changes = heading
                .changes
                .map(|files| format!(" ● {files}"))
                .unwrap_or_default();
            if group.folded {
                let urgent = group.urgent().map(|(_, label)| format!(" {label}"));
                let urgent = urgent.unwrap_or_default();
                lines.push(format!(
                    "  {}{changes} {}{urgent}",
                    heading.name,
                    group.count()
                ));
                continue;
            }
            lines.push(format!("  {}{changes}: {}", heading.name, titles(group)));
        }
        if !branch.vacant.is_empty() {
            let names = branch.vacant.iter().filter_map(|it| it.heading.as_ref());
            let names: Vec<_> = names.map(|it| it.name.as_str()).collect();
            lines.push(format!("  {}: {}", more_worktrees(names.len()), names.join(", ")));
        }
    }
    lines
}

fn shows(app: &App, text: &str) -> bool {
    Simulator::with_size(iced::Settings::default(), SIZE, app.view())
        .find(text)
        .is_ok()
}

/// The issue's example, looked at once.
async fn example() -> (Place, App, Vec<String>) {
    let place = Place::new();
    let ids = place
        .projects(&["dev/api", "dev/web", "dev/old-repo"])
        .await;
    let [api, web, old] = [&ids[0], &ids[1], &ids[2]].map(|id| Some(id.as_str()));
    place.thread(None, "Loose ideas", None).await;
    place.thread(old, "Very old", Some("dev/old-repo")).await;
    place.thread(web, "Pricing", Some("dev/web")).await;
    place.thread(api, "Update docs", Some("dev/api")).await;
    place.thread(api, "Fix login", Some(LOGIN)).await;
    place.thread(api, "Refactor auth", Some(LOGIN)).await;
    place.change("dev/api", 2);
    place.change(LOGIN, 3);
    fs::remove_dir_all(place.root.join("dev/old-repo")).unwrap();
    let mut app = boot(place.data()).await;
    look(&mut app).await;
    (place, app, ids)
}

#[tokio::test]
async fn ca1_the_toggle_changes_between_the_projects_and_the_sections_and_is_kept() {
    let (place, mut app, _) = example().await;
    assert!(app.by_project(), "by project at first");
    fs::write(
        place.root.join("data/preferences.json"),
        r#"{"emptyOpacity":40}"#,
    )
    .unwrap();
    app = boot(place.data()).await;
    assert!(app.by_project());
    type_text(&mut app, "not sent yet");
    let question = app.question();
    let mut window = Window::open(app, SIZE).await;
    assert!(window.visible("Refactor auth").is_some());
    assert!(window.visible("api").is_some());
    assert!(window.visible("Active 6").is_none());

    window.press("By project").await;
    assert!(!window.app.by_project());
    assert!(window.visible("Active 6").is_some());
    assert_eq!(window.app.threads().active.len(), 6);
    assert_eq!(window.app.composer_text(), "not sent yet");
    assert_eq!(window.app.question(), question);

    let app = boot(place.data()).await;
    assert!(!app.by_project(), "kept across a restart");
    assert_eq!(app.chat_background().empty_opacity, 40, "and the rest too");
    let mut window = Window::open(app, SIZE).await;
    window.press("By project").await;
    let app = boot(place.data()).await;
    assert!(app.by_project());
    assert_eq!(app.chat_background().empty_opacity, 40);
}

#[tokio::test]
async fn ca1_the_open_thread_stays_and_a_reply_has_no_section() {
    let (place, mut app, _) = example().await;
    let thread = app.tree()[0].groups[0].threads[0].conversation.id.clone();
    open(&mut app, &thread).await;
    drop(start(&mut app, "go"));
    type_text(&mut app, "next");
    assert_eq!(app.threads().working.len(), 1);
    assert!(!shows(&app, "Working 1"));
    let group = &app.tree()[0].groups[0];
    assert!(
        group.threads[0].label.starts_with("Working "),
        "{}",
        group.threads[0].label
    );
    tell(&mut app, Event::ToggleView).await;
    assert!(shows(&app, "Working 1"));
    assert_eq!(app.selected(), Some(thread.as_str()));
    assert_eq!(app.composer_text(), "next");
    drop(place);
}

#[tokio::test]
async fn ca2_ca3_each_thread_is_in_the_innermost_worktree_of_its_folder() {
    let (place, app, ids) = example().await;
    assert_eq!(
        tree(&app),
        [
            "api",
            "  main ● 2: Update docs",
            "  fix-login ● 3: Refactor auth, Fix login",
            "  docs-v2: ",
            "web",
            "  main: Pricing",
            "old-repo Folder not found",
            "  Very old",
            "No project",
            "  Loose ideas",
        ]
    );
    let hint = app.tree()[0].groups[1].heading.as_ref().unwrap().hint();
    assert_eq!(
        hint,
        Some(talo_app::repository_label(&place.folder(LOGIN), None))
    );
    for text in ["fix-login", "docs-v2", "● 3", "No project"] {
        assert!(shows(&app, text), "{text}");
    }
    assert!(!shows(&app, "No threads"));
    // The row is that of the other view, and a click opens it.
    let row = app.tree()[0].groups[1].threads[0].clone();
    let same = app.threads().active.into_iter();
    let same = same
        .into_iter()
        .find(|it| it.conversation.id == row.conversation.id)
        .unwrap();
    assert_eq!(
        (same.state, same.label, same.place),
        (row.state, row.label, row.place)
    );
    let id = row.conversation.id.clone();
    let mut window = Window::open(app, SIZE).await;
    window.press("Refactor auth").await;
    assert_eq!(window.app.selected(), Some(id.as_str()));

    // A folder inside a worktree, one of another repository, and none.
    fs::create_dir(place.root.join(LOGIN).join("src")).unwrap();
    git(&place.root.join(DOCS), &["checkout", "-q", "--detach"]);
    let db = place.core();
    let deep = place.folder(&format!("{LOGIN}/src"));
    let old = |title: &str, folder: Option<&str>| {
        let api = Some(ids[0].as_str());
        let db = db.database();
        db.create_conversation_with_repository(api, title, folder, None)
            .unwrap()
    };
    old("Deep", Some(&deep));
    old("Elsewhere", Some(&place.folder("dev/web")));
    old("Nowhere", None);
    let mut app = boot(place.data()).await;
    look(&mut app).await;
    let mut head = Command::new("git");
    let head = head
        .args(["rev-parse", "HEAD"])
        .current_dir(place.root.join(DOCS));
    let commit = String::from_utf8(head.output().unwrap().stdout).unwrap();
    assert_eq!(
        tree(&app)[..6],
        [
            "api".to_owned(),
            "  main ● 2: Update docs".into(),
            "  fix-login ● 3: Deep, Refactor auth, Fix login".into(),
            format!("  {} detached: ", &commit[..7]),
            "  Other folders: Elsewhere".into(),
            "  No repository: Nowhere".into(),
        ]
    );
}

#[tokio::test]
async fn the_worktrees_without_threads_are_one_line_until_it_is_opened() {
    let (place, mut app, ids) = example().await;
    assert!(app.tree()[0].vacant.is_empty(), "one alone has its own line");
    place.worktree("dev/more", "more");
    place.change("dev/more", 1);
    look(&mut app).await;
    let line = more_worktrees(2);
    assert_eq!(line, "2 more worktrees");
    let names = |groups: &[Group<'_>]| -> Vec<String> {
        let names = groups.iter().filter_map(|it| it.heading.as_ref());
        names.map(|it| it.name.clone()).collect()
    };
    assert_eq!(names(&app.tree()[0].groups), ["main", "fix-login"]);
    assert_eq!(names(&app.tree()[0].vacant), ["docs-v2", "more"]);
    assert!(shows(&app, &line) && !shows(&app, "docs-v2"));
    let more = place.root.join("dev/more");
    assert!(!app.counted_worktrees().contains(&more), "it is not seen");

    fold(&mut app, Node::Vacant(ids[0].clone())).await;
    look(&mut app).await;
    assert!(shows(&app, "docs-v2") && shows(&app, "more") && shows(&app, "● 1"));
    assert!(app.counted_worktrees().contains(&more));

    // The one at work goes first, and then back.
    let thread = app.tree()[0].groups[1].threads[0].conversation.id.clone();
    open(&mut app, &thread).await;
    drop(start(&mut app, "go"));
    assert_eq!(names(&app.tree()[0].groups), ["fix-login", "main"]);
    let ended = Message::Finished {
        conversation_id: thread,
        error: None,
    };
    send(&mut app, ended).await;
    assert_eq!(names(&app.tree()[0].groups), ["main", "fix-login"]);
}

#[tokio::test]
async fn the_lines_of_the_worktrees_change_while_the_window_is_open() {
    let (place, app, ids) = example().await;
    let mut window = Window::open(app, SIZE).await;
    for name in ["one", "two", "three"] {
        place.worktree(&format!("dev/{name}"), name);
        look(&mut window.app).await;
        window.next_frame(Instant::now());
    }
    window.send(Message::ByProject(Event::Fold(Node::Vacant(ids[0].clone())))).await;
    window.next_frame(Instant::now() + Duration::from_secs(1));
    assert!(window.visible("three").is_some());
    let api = place.root.join("dev/api");
    for name in ["docs", "one", "two"] {
        let folder = place.folder(&format!("dev/{name}"));
        git(&api, &["worktree", "remove", "--force", &folder]);
        look(&mut window.app).await;
        window.next_frame(Instant::now());
    }
    let thread = window.app.tree()[0].groups[1].threads[0].conversation.id.clone();
    open(&mut window.app, &thread).await;
    drop(start(&mut window.app, "go"));
    window.next_frame(Instant::now());
    assert!(window.visible("three").is_some());
}

#[tokio::test]
async fn what_unfolds_does_it_little_by_little_and_at_once_with_less_motion() {
    let (_place, app, ids) = example().await;
    let mut window = Window::open(app, SIZE).await;
    let fold = || Message::ByProject(Event::Fold(Node::Project(ids[0].clone())));
    assert!(!window.moves());
    let task = window.app.update(fold());
    drop(task);
    assert!(window.moves());
    let later = Instant::now() + Duration::from_secs(1);
    window.next_frame(later);
    let after = window.next_frame(later).is_none_or(|next| next - later > Duration::from_millis(100));
    assert!(after, "it ended");
    window.send(Message::ByProject(Event::LessMotion(true))).await;
    window.send(fold()).await;
    assert!(!window.moves());
}

#[tokio::test]
async fn ca3_what_is_folded_says_how_many_and_the_most_urgent() {
    let (_place, mut app, ids) = example().await;
    let find = |app: &App, title: &str| {
        let rows = app.threads().active;
        rows.iter()
            .find(|row| row.conversation.title == title)
            .unwrap()
            .conversation
            .id
            .clone()
    };
    let [login, auth, web] =
        ["Fix login", "Refactor auth", "Pricing"].map(|title| find(&app, title));
    for (thread, error) in [
        (&login, Some("out of credit")),
        (&auth, None),
        (&web, Some("no")),
    ] {
        open(&mut app, thread).await;
        drop(start(&mut app, "go"));
        if error.is_none() {
            continue;
        }
        send(&mut app, Message::NewConversation).await;
        let ended = Message::Finished {
            conversation_id: thread.clone(),
            error: error.map(str::to_owned),
        };
        send(&mut app, ended).await;
    }
    let worktree = app.tree()[0].groups[1].node.clone();
    for node in [
        Node::Project(ids[1].clone()),
        Node::NoProject,
        worktree.clone(),
    ] {
        fold(&mut app, node).await;
    }
    let lines = tree(&app);
    assert_eq!(lines[2], "  fix-login ● 3 2 Failed");
    assert_eq!(lines[4], "web 1 Failed");
    assert_eq!(lines[7], "No project 1");
    assert!(shows(&app, "Failed"));
    assert!(!shows(&app, "Pricing"));

    // Who waits for me goes first.
    let approval = AgentEvent::Approval {
        id: "a".into(),
        title: "Run this command?".into(),
        detail: "ls".into(),
        subagent: None,
    };
    for (number, event) in [(1, AgentEvent::Started), (2, approval)] {
        let notification = AgentNotification {
            conversation_id: auth.clone(),
            message_id: "r".into(),
            part_id: None,
            number,
            event,
        };
        send(&mut app, Message::Agent(notification)).await;
    }
    assert_eq!(tree(&app)[1], "  fix-login ● 3 2 Approval");
    fold(&mut app, Node::Project(ids[0].clone())).await;
    assert_eq!(tree(&app)[0], "api 3 Approval");
    assert!(shows(&app, "Approval"));

    // A click on the heading unfolds it.
    let mut window = Window::open(app, SIZE).await;
    window.press("web").await;
    assert!(window.visible("Pricing").is_some());
}

/// The rings of the projects, and of the threads without one.
fn rings(app: &App) -> Vec<Ring> {
    app.tree()
        .iter()
        .map(|branch| app.project_ring(branch))
        .collect()
}

#[tokio::test]
async fn the_ring_of_a_project_has_its_most_urgent_state_folded_or_not() {
    let (_place, mut app, ids) = example().await;
    // Nothing to say, and a folder that is gone.
    assert_eq!(
        rings(&app),
        [Ring::Empty, Ring::Empty, Ring::Gone, Ring::Empty]
    );
    let id = |app: &App, branch: usize, group: usize| {
        app.tree()[branch].groups[group].threads[0]
            .conversation
            .id
            .clone()
    };
    let (auth, web) = (id(&app, 0, 1), id(&app, 1, 0));
    open(&mut app, &web).await;
    drop(start(&mut app, "go"));
    send(&mut app, Message::NewConversation).await;
    assert_eq!(rings(&app)[1], Ring::State(State::Working));
    let ended = Message::Finished {
        conversation_id: web,
        error: Some("no".into()),
    };
    send(&mut app, ended).await;
    open(&mut app, &auth).await;
    drop(start(&mut app, "go"));
    let states = [Ring::State(State::Working), Ring::State(State::Failed)];
    assert_eq!(rings(&app)[..2], states);

    // Its color is never alone: the state is written in the heading too, also unfolded.
    let failed = |window: &mut Window| window.count("Failed");
    let mut window = Window::open(app, SIZE).await;
    assert_eq!(failed(&mut window), 2, "the project and its thread");
    window
        .send(Message::ByProject(Event::Fold(Node::Project(
            ids[1].clone(),
        ))))
        .await;
    assert_eq!(failed(&mut window), 1);
    assert_eq!(rings(&window.app)[..2], states);

    // Who waits for me goes before who works.
    let approval = AgentEvent::Approval {
        id: "a".into(),
        title: "Run this command?".into(),
        detail: "ls".into(),
        subagent: None,
    };
    for (number, event) in [(1, AgentEvent::Started), (2, approval)] {
        let notification = AgentNotification {
            conversation_id: auth.clone(),
            message_id: "r".into(),
            part_id: None,
            number,
            event,
        };
        window.send(Message::Agent(notification)).await;
    }
    assert_eq!(rings(&window.app)[0], Ring::State(State::Approval));
}

/// What unfolds or changes its place gets there.
fn rest(window: &mut Window) {
    let now = Instant::now();
    window.next_frame(now);
    window.next_frame(now + Duration::from_secs(1));
}

#[tokio::test]
async fn the_ring_turns_only_while_a_project_at_work_can_be_seen() {
    let (_place, app, ids) = example().await;
    let mut window = Window::open(app, SIZE).await;
    assert!(!window.moves(), "nothing works");
    let thread = window.app.tree()[0].groups[0].threads[0]
        .conversation
        .id
        .clone();
    open(&mut window.app, &thread).await;
    drop(start(&mut window.app, "go"));
    // What moves in its chat is not on screen.
    window.send(Message::NewConversation).await;
    assert!(window.moves());
    window
        .send(Message::ByProject(Event::Fold(Node::Project(
            ids[0].clone(),
        ))))
        .await;
    assert!(window.moves(), "folded, it is seen too");

    for (stops, goes_on) in [
        (Event::Visible(false), Event::Visible(true)),
        (Event::LessMotion(true), Event::LessMotion(false)),
    ] {
        let told = format!("{stops:?}");
        window.send(Message::ByProject(stops)).await;
        assert!(!window.moves(), "{told}");
        window.send(Message::ByProject(goes_on)).await;
        assert!(window.moves(), "{told}");
    }

    // Scrolled out of sight.
    window
        .send(Message::ByProject(Event::Fold(Node::Project(
            ids[0].clone(),
        ))))
        .await;
    window.resize(Size::new(1100.0, 300.0)).await;
    rest(&mut window);
    assert!(window.moves());
    window
        .wheel_at(iced::Point::new(100.0, 180.0), -2000.0)
        .await;
    assert!(!window.moves());

    let ended = Message::Finished {
        conversation_id: thread,
        error: None,
    };
    window.send(ended).await;
    window
        .wheel_at(iced::Point::new(100.0, 180.0), 2000.0)
        .await;
    rest(&mut window);
    assert!(!window.moves(), "it ended");
}

#[tokio::test]
async fn ca4_no_number_without_changes_or_when_git_does_not_say() {
    let (place, mut app, _) = example().await;
    let changes = |app: &App, group: usize| {
        let heading = app.tree()[0].groups[group].heading.clone().unwrap();
        (heading.changes, heading.unread)
    };
    assert_eq!(changes(&app, 1), (Some(3), false));
    assert_eq!(changes(&app, 2), (None, false));
    // Its data is broken: the number of before is not true any more.
    fs::write(
        place.root.join("dev/api/.git/worktrees/login/index"),
        "broken",
    )
    .unwrap();
    let told = first(changed(&place.root.join(LOGIN))).await;
    send(&mut app, told).await;
    assert_eq!(changes(&app, 1), (None, true));
    let hint = app.tree()[0].groups[1]
        .heading
        .as_ref()
        .unwrap()
        .hint()
        .unwrap();
    assert!(hint.ends_with("\nCould not read changes"), "{hint}");
}

#[tokio::test]
async fn ca5_what_changes_from_a_terminal_is_told_in_less_than_5_seconds() {
    let (place, mut app, _) = example().await;
    let project = app.listed_projects()[0].clone();
    let mut looks = Box::pin(listed(&project));
    let told = looks.next().await.unwrap();
    send(&mut app, told).await;
    let api = place.root.join("dev/api");

    let start = Instant::now();
    place.worktree("dev/new", "brand-new");
    let told = looks.next().await.unwrap();
    assert!(
        start.elapsed() < Duration::from_secs(5),
        "{:?}",
        start.elapsed()
    );
    send(&mut app, told).await;
    assert_eq!(tree(&app)[3], "  2 more worktrees: docs-v2, brand-new");

    let start = Instant::now();
    git(&api, &["switch", "-q", "-c", "other"]);
    let told = looks.next().await.unwrap();
    assert!(
        start.elapsed() < Duration::from_secs(5),
        "{:?}",
        start.elapsed()
    );
    send(&mut app, told).await;
    assert_eq!(tree(&app)[1], "  other ● 2: Update docs");

    // Its threads stay, and can be read.
    let mut places = Box::pin(folders(&app.thread_folders()));
    let told = places.next().await.unwrap();
    send(&mut app, told).await;
    let start = Instant::now();
    git(
        &api,
        &["worktree", "remove", "--force", &place.folder(LOGIN)],
    );
    for told in [looks.next().await.unwrap(), places.next().await.unwrap()] {
        send(&mut app, told).await;
    }
    assert!(
        start.elapsed() < Duration::from_secs(5),
        "{:?}",
        start.elapsed()
    );
    let lines = tree(&app);
    assert_eq!(
        lines[1..4],
        [
            "  other ● 2: Update docs",
            "  Folder not found: Refactor auth, Fix login",
            "  2 more worktrees: docs-v2, brand-new",
        ]
    );
    let id = app.tree()[0].groups[1].threads[0].conversation.id.clone();
    open(&mut app, &id).await;
    assert_eq!(app.selected(), Some(id.as_str()));
    // Deleted by hand, git goes on listing it.
    fs::remove_dir_all(place.root.join(DOCS)).unwrap();
    let told = looks.next().await.unwrap();
    send(&mut app, told).await;
    assert!(!tree(&app).iter().any(|line| line.contains("docs-v2")));
}

#[cfg(unix)]
#[tokio::test]
async fn ca6_a_slow_worktree_is_asked_once_at_a_time_and_the_others_go_on() {
    use std::os::unix::fs::PermissionsExt;

    let (place, app, _) = example().await;
    let log = place.root.join("log");
    let filter = place.root.join("filter");
    // Git runs it to know if a file of that worktree is the same, and waits for it.
    let script = format!(
        "#!/bin/sh\necho start >> '{0}'\nsleep 3\necho end >> '{0}'\ncat\n",
        log.display()
    );
    fs::write(&filter, script).unwrap();
    fs::set_permissions(&filter, fs::Permissions::from_mode(0o755)).unwrap();
    let slow = place.root.join(LOGIN);
    fs::write(slow.join("slow.txt"), "a").unwrap();
    git(&slow, &["add", "slow.txt"]);
    git(&slow, &["commit", "-q", "-m", "slow"]);
    git(
        &slow,
        &["config", "filter.slow.clean", filter.to_str().unwrap()],
    );
    fs::write(
        place.root.join("dev/api/.git/info/attributes"),
        "slow.txt filter=slow\n",
    )
    .unwrap();
    // The same, written later.
    fs::write(slow.join("slow.txt"), "a").unwrap();

    let begin = Instant::now();
    let slow = tokio::spawn(async move {
        let mut looks = Box::pin(changed(&slow));
        looks.next().await.unwrap();
        let answered = begin.elapsed();
        // It has nothing more to tell, but it goes on looking.
        let _ = tokio::time::timeout(Duration::from_secs(6), looks.next()).await;
        answered
    });
    let mut main = Box::pin(changed(&place.root.join("dev/api")));
    main.next().await.unwrap();
    place.change("dev/api", 5);
    let told = main.next().await.unwrap();
    assert!(matches!(
        told,
        Message::ByProject(Event::Changed { files: Some(5), .. })
    ));
    let answered = slow.await.unwrap();
    assert!(answered >= Duration::from_secs(3), "{answered:?}");
    let log = fs::read_to_string(log).unwrap();
    let lines: Vec<_> = log.lines().collect();
    assert!(lines.len() > 2, "it was asked again: {log}");
    for pair in lines.chunks(2) {
        assert!(matches!(pair, ["start", "end"] | ["start"]), "{log}");
    }
    drop(app);
}

#[tokio::test]
async fn ca6_what_is_not_seen_is_not_asked() {
    let (place, mut app, ids) = example().await;
    let asked = |app: &App| {
        let projects = app
            .listed_projects()
            .into_iter()
            .map(|(id, _)| id)
            .collect::<Vec<_>>();
        (
            projects,
            app.counted_worktrees().len(),
            app.thread_folders().len(),
        )
    };
    // Nor the one whose folder is gone.
    assert_eq!(asked(&app), (ids[..2].to_vec(), 4, 3));
    fold(&mut app, Node::Project(ids[0].clone())).await;
    assert_eq!(asked(&app), (ids[1..2].to_vec(), 1, 1));
    fold(&mut app, Node::Project(ids[0].clone())).await;
    for (hide, back) in [
        (
            Message::ByProject(Event::Visible(false)),
            Message::ByProject(Event::Visible(true)),
        ),
        (Message::ToggleSidebar, Message::ToggleSidebar),
        (
            Message::ByProject(Event::ToggleView),
            Message::ByProject(Event::ToggleView),
        ),
    ] {
        send(&mut app, hide).await;
        assert_eq!(asked(&app), (Vec::new(), 0, 0));
        send(&mut app, back).await;
        assert_eq!(asked(&app), (ids[..2].to_vec(), 4, 3));
    }
    drop(place);
}

#[tokio::test]
async fn ca7_a_new_thread_starts_in_the_folder_of_a_worktree() {
    let (place, mut app, ids) = example().await;
    type_text(&mut app, "kept");
    let thread = app.tree()[0].groups[0].threads[0].conversation.id.clone();
    open(&mut app, &thread).await;
    send(&mut app, Message::OpenSettings).await;
    let here = Event::NewThread {
        project: ids[0].clone(),
        worktree: place.root.join(DOCS),
    };
    for folder in [LOGIN, DOCS] {
        let id = Id::from(here_id(&place.root.join(folder)));
        let mut screen = Simulator::with_size(iced::Settings::default(), SIZE, app.view());
        screen.click(iced_test::selector::id(id)).unwrap();
        let told: Vec<_> = screen.into_messages().map(|it| format!("{it:?}")).collect();
        assert_eq!(told.len(), 1, "it does not fold it too: {told:?}");
        assert!(told[0].contains(&place.folder(folder)), "{told:?}");
    }
    tell(&mut app, here).await;
    assert_eq!(app.screen(), Screen::Chat);
    assert_eq!(app.selected(), None);
    assert_eq!(app.composer_text(), "kept");
    assert_eq!(
        app.question().unwrap(),
        "What do you want to work on in api?"
    );
    let label = talo_app::repository_label(&place.folder(DOCS), Some("docs-v2"));
    assert_eq!(app.repository_label(), Some(label));
    assert!(shows(&app, "docs-v2"));

    let mut run = start(&mut app, "hello");
    while app.chat().is_none() {
        let created = run.next().await.expect("the thread is created");
        send(&mut app, created).await;
    }
    let thread = &app.chat().unwrap().conversation;
    assert_eq!(thread.repository_path, Some(place.folder(DOCS)));
    assert_eq!(thread.project_id, Some(ids[0].clone()));
}

#[tokio::test]
async fn the_plus_of_a_project_starts_a_thread_in_its_main_checkout() {
    let (place, mut app, ids) = example().await;
    send(
        &mut app,
        Message::Projects(projects::Event::Missing([ids[2].clone()].into())),
    )
    .await;
    let thread = app.tree()[0].groups[0].threads[0].conversation.id.clone();
    open(&mut app, &thread).await;
    assert_eq!(new_thread_in("api"), "New thread in api");
    let plus = |id: &str| Id::from(plus_id(id));
    let mut window = Window::open(app, SIZE).await;
    assert!(
        window.visible(plus(&ids[2])).is_none(),
        "its folder is gone"
    );
    for folded in [false, true] {
        if folded {
            let node = Node::Project(ids[0].clone());
            window.send(Message::ByProject(Event::Fold(node))).await;
        }
        let before = tree(&window.app);
        window.press(plus(&ids[0])).await;
        assert_eq!(tree(&window.app), before, "it does not fold");
        assert_eq!(window.app.selected(), None);
        let label = talo_app::repository_label(&place.folder("dev/api"), Some("main"));
        assert_eq!(window.app.repository_label(), Some(label));
        window.press(plus(&ids[1])).await;
        let question = window.app.question().unwrap();
        assert_eq!(question, "What do you want to work on in web?");
    }
}

#[tokio::test]
async fn the_heading_of_a_project_fits_in_the_narrowest_sidebar() {
    let place = Place::new();
    let ids = place.projects(&["dev/api"]).await;
    let thread = place.thread(Some(&ids[0]), "Work", Some("dev/api")).await;
    let mut names = Vec::new();
    for width in [400_u16, 256, 208] {
        let preferences = format!(r#"{{"sidebarWidth":{width}}}"#);
        fs::write(place.root.join("data/preferences.json"), preferences).unwrap();
        let mut app = boot(place.data()).await;
        assert_eq!(app.sidebar_width(), Some(f32::from(width)));
        look(&mut app).await;
        open(&mut app, &thread).await;
        let mut run = start(&mut app, "permiso");
        while app.tree()[0]
            .urgent()
            .is_none_or(|(state, _)| state != State::Approval)
        {
            let message = run.next().await.expect("it asks");
            send(&mut app, message).await;
        }
        // Only the heading of the project has them.
        fold_in(&mut app, &ids[0]).await;
        let mut window = Window::open(app, SIZE).await;
        let parts = |window: &mut Window| {
            let mut parts = vec![window.visible("api").unwrap(), window.visible("1").unwrap()];
            // Where it does not fit, its icon and the ring say it.
            let state = window.visible("Approval");
            assert_eq!(state.is_some(), width > 208);
            parts.extend(state);
            parts.push(window.visible(Id::from(plus_id(&ids[0]))).unwrap());
            for pair in parts.windows(2) {
                assert!(pair[0].x + pair[0].width <= pair[1].x, "{width}: {parts:?}");
            }
            parts
        };
        let still = parts(&mut window);
        let plus = still[still.len() - 1];
        assert!(plus.x + plus.width <= f32::from(width) - 8.0);
        names.push(still[0].width);
        assert!(window.visible("All projects").is_some(), "not cut either");
        // The pointer over it moves nothing.
        let position = plus.center();
        let moved = iced::mouse::Event::CursorMoved { position };
        window.mouse(position, moved).await;
        assert_eq!(parts(&mut window), still);
        window.send(Message::Stop).await;
    }
    assert!(
        names.iter().all(|name| *name == names[0]),
        "whole: {names:?}"
    );
}

#[tokio::test]
async fn the_name_of_a_project_is_cut_only_when_it_does_not_fit() {
    const LONG: &str = "a-project-with-a-name-longer-than-any-sidebar-that-somebody-has";
    let place = Place::new();
    let nutri = place.root.join("dev/nutri-bot");
    let long = place.root.join("dev").join(LONG);
    repository(&nutri);
    repository(&long);
    let folders = ["dev/nutri-bot", "dev/old-repo", &format!("dev/{LONG}")];
    let ids = place.projects(&folders).await;
    let thread = place.thread(Some(&ids[0]), "Work", Some("dev/nutri-bot"));
    let thread = thread.await;
    let old = place.thread(Some(&ids[1]), "Old", Some("dev/old-repo"));
    old.await;
    fs::remove_dir_all(place.root.join("dev/old-repo")).unwrap();
    let mut whole = Vec::new();
    for width in [400_u16, 256, 208] {
        let preferences = format!(r#"{{"sidebarWidth":{width}}}"#);
        fs::write(place.root.join("data/preferences.json"), preferences).unwrap();
        let mut app = boot(place.data()).await;
        let gone = projects::Event::Missing(vec![ids[1].clone()]);
        send(&mut app, Message::Projects(gone)).await;
        open(&mut app, &thread).await;
        drop(start(&mut app, "go"));
        let hint = |app: &App, project: usize| app.project_hint(&app.tree()[project]).unwrap();
        assert!(hint(&app, 0).contains("Working"));
        assert!(hint(&app, 1).ends_with("Folder not found"));
        for id in &ids {
            fold_in(&mut app, id).await;
        }
        let mut window = Window::open(app, SIZE).await;
        let right = f32::from(width) - 16.0;
        let mut names = Vec::new();
        for name in ["nutri-bot", "old-repo"] {
            let seen = window.visible(name);
            names.push(
                seen.unwrap_or_else(|| panic!("{width}: {name} is cut"))
                    .width,
            );
        }
        whole.push(names);
        let reason = window.visible("Folder not found");
        // Between them it depends on the font.
        assert!(width == 256 || reason.is_some() == (width == 400));

        // As much as fits of the one that does not.
        let cut = (4..LONG.len()).find_map(|chars| {
            let cut = window.visible(talo_app::truncate(LONG, chars))?;
            Some((cut, chars))
        });
        let (cut, chars) = cut.expect("it is cut");
        let count = window.visible(Id::from(plus_id(&ids[2]))).unwrap().x - 20.0;
        let free = count - (cut.x + cut.width);
        assert!((0.0..14.0).contains(&free), "{width}: {free} free, {chars}");

        // Nothing moves as the time of a reply goes by.
        let mut places = Vec::new();
        for seconds in [1, 9, 10, 11, 48, 59, 60, 600, 3599] {
            let now = std::time::SystemTime::now() + Duration::from_secs(seconds);
            window.send(Message::Tick(now)).await;
            let name = window.visible("nutri-bot").unwrap();
            let count = window.visible("1").unwrap();
            let plus = window.visible(Id::from(plus_id(&ids[0]))).unwrap();
            assert!(name.x + name.width <= count.x && count.x < plus.x);
            assert!(plus.x + plus.width <= right + 0.5);
            places.push((name, count, plus));
        }
        assert!(places.iter().all(|it| *it == places[0]), "{places:?}");
    }
    assert!(whole.iter().all(|it| *it == whole[0]), "whole: {whole:?}");
}

#[tokio::test]
async fn the_ring_draws_no_more_than_15_frames_a_second() {
    let (_place, mut app, ids) = example().await;
    // Several at work, in steps of their own, would double them.
    for project in [0, 1] {
        let thread = &app.tree()[project].groups[0].threads[0];
        let thread = thread.conversation.id.clone();
        open(&mut app, &thread).await;
        drop(start(&mut app, "go"));
    }
    fold_in(&mut app, &ids[0]).await;
    let mut window = Window::open(app, SIZE).await;
    // The message sent came in already.
    let start = Instant::now() + Duration::from_secs(1);
    let end = start + Duration::from_secs(10);
    let (mut now, mut frames) = (start, 0);
    while now < end {
        // As a window does: a bit later than asked.
        let next = window.next_frame(now).unwrap() + Duration::from_millis(1);
        assert!(next > now);
        (now, frames) = (next, frames + 1);
    }
    assert!((110..=150).contains(&frames), "{frames} in 10 seconds");
}

async fn fold_in(app: &mut App, project: &str) {
    fold(app, Node::Project(project.to_owned())).await;
}

#[tokio::test]
async fn over_the_projects_there_is_one_line_and_no_general_new_thread() {
    let (_place, mut app, ids) = example().await;
    assert!(!shows(&app, "Threads") && !shows(&app, "New thread"));
    let mut window = Window::open(app, SIZE).await;
    let filter = window.visible("All projects").unwrap();
    let toggle = window.visible("By project").unwrap();
    assert!((filter.center_y() - toggle.center_y()).abs() < 1.0);
    // By section there are no headings to start one in.
    window.press("By project").await;
    app = window.app;
    assert!(!shows(&app, "Threads") && shows(&app, "New thread"));
    // Nor when the folder of every project is gone.
    tell(&mut app, Event::ToggleView).await;
    let gone = projects::Event::Missing(ids.into_iter().collect());
    send(&mut app, Message::Projects(gone)).await;
    assert!(shows(&app, "New thread"));

    let empty = tempdir().unwrap();
    let app = boot(empty.path().to_path_buf()).await;
    assert!(app.by_project());
    assert!(shows(&app, "New thread") && shows(&app, "Add project…"));
}

#[tokio::test]
async fn the_letters_of_the_projects_have_different_colors() {
    let place = Place::new();
    for name in ["a", "b", "c", "d", "e"] {
        repository(&place.root.join("dev").join(name));
    }
    let folders = [
        "dev/a", "dev/b", "dev/c", "dev/d", "dev/e", "dev/api", "dev/web",
    ];
    let ids = place.projects(&folders).await;
    let colors =
        |app: &App| -> Vec<f32> { ids.iter().filter_map(|id| app.project_hue(id)).collect() };
    let mut app = boot(place.data()).await;
    let first = colors(&app);
    let mut different = first.clone();
    different.sort_by(f32::total_cmp);
    different.dedup();
    assert_eq!(different.len(), folders.len(), "{first:?}");
    // The same one folded, filtered, after a restart and with one more.
    fold_in(&mut app, &ids[0]).await;
    send(&mut app, Message::SelectProject(Some(ids[3].clone()))).await;
    assert_eq!(colors(&app), first);
    place.projects(&["dev/old-repo"]).await;
    assert_eq!(colors(&boot(place.data()).await), first);
}

#[tokio::test]
async fn ca8_without_projects_or_without_the_folder_of_one() {
    let place = Place::new();
    place.thread(None, "Loose ideas", None).await;
    let app = boot(place.data()).await;
    for text in [
        "No projects yet",
        "Add project…",
        "No project",
        "Loose ideas",
    ] {
        assert!(shows(&app, text), "{text}");
    }
    let (_place, app, _) = example().await;
    for text in ["Folder not found", "Very old", "fix-login", "Pricing"] {
        assert!(shows(&app, text), "{text}");
    }
}

#[tokio::test]
async fn until_git_answers_the_threads_are_under_their_project() {
    let (place, _, ids) = example().await;
    // The new thread is in the folder of the last one, whose repository is read for the message field.
    place.thread(Some(&ids[1]), "Prices", Some("dev/web")).await;
    let mut app = boot(place.data()).await;
    assert_eq!(
        tree(&app)[..2],
        ["api", "  Refactor auth, Fix login, Update docs"]
    );
    // It does not answer: what it said before stays, and the pointer over the project says it.
    look(&mut app).await;
    let before = tree(&app);
    let failed = Event::Listed {
        project: ids[0].clone(),
        result: Err("slow".into()),
    };
    tell(&mut app, failed).await;
    assert_eq!(tree(&app), before);
}

#[tokio::test]
async fn the_pinned_the_settled_and_the_filter_are_there_by_project() {
    use talo_app::organize::Event as Organize;

    let (_place, mut app, ids) = example().await;
    let threads = &app.tree()[0].groups[1].threads;
    let [auth, login] = [0, 1].map(|index: usize| threads[index].conversation.id.clone());
    send(&mut app, Message::Organize(Organize::Pin(login))).await;
    assert_eq!(tree(&app)[2], "  fix-login ● 3: Fix login, Refactor auth");
    assert!(app.tree()[0].groups[1].threads[0].pinned);
    assert!(Simulator::new(app.view()).find(iced_test::selector::id(talo_app::sidebar::UNPIN_ROW)).is_ok());
    send(&mut app, Message::Organize(Organize::Settle(auth.clone()))).await;
    let mut window = Window::open(app, SIZE).await;
    assert!(window.visible("Refactor auth").is_none());
    window.press("Settled 1").await;
    assert!(window.visible("Refactor auth").is_some());
    assert!(window.visible("Move to Active").is_some());
    let mut app = window.app;
    send(&mut app, Message::Organize(Organize::MoveToActive(auth))).await;
    assert_eq!(tree(&app)[2], "  fix-login ● 3: Fix login, Refactor auth");

    // The filter leaves its project alone in the tree.
    let toggle = projects::Event::Toggle(projects::Control::Filter);
    send(&mut app, Message::Projects(toggle)).await;
    let pick = projects::Pick::Project(ids[1].clone());
    send(&mut app, Message::Projects(projects::Event::Pick(pick))).await;
    assert_eq!(tree(&app), ["web", "  main: Pricing"]);
}

/// What a thread is under already says where it is.
#[tokio::test]
async fn s20_a_thread_is_one_line_by_project() {
    let (_place, app, _ids) = example().await;
    let place = app.threads().active[0].place.clone();
    let mut window = Window::open(app, SIZE).await;
    assert!(window.visible(place.as_str()).is_none(), "{place}");
    let [auth, login] = ["Refactor auth", "Fix login"].map(|title| window.visible(title).unwrap().y);
    assert!((auth - login).abs() < 34.0, "{auth} {login}");
}

/// Also of the usual agent.
#[tokio::test]
async fn a_thread_has_the_logo_of_its_agent_at_its_right_end_by_project() {
    let (_place, app, _ids) = example().await;
    let mut window = Window::open(app, SIZE).await;
    let title = window.visible("Fix login").unwrap();
    let (picture, _) = window.picture(Instant::now());
    let [red, green, blue, _] = talo_app::theme::CLAUDE.into_rgba8();
    let near = |pixel: &[u8]| {
        [(pixel[0], red), (pixel[1], green), (pixel[2], blue)].iter().all(|(a, b)| a.abs_diff(*b) < 12)
    };
    let width = SIZE.width as usize * 2;
    let logo = |from: f32, to: f32| {
        (title.y as usize * 2..(title.y + title.height) as usize * 2)
            .flat_map(|y| (from as usize * 2..to as usize * 2).map(move |x| (y * width + x) * 4))
            .filter(|at| near(&picture[*at..at + 4]))
            .count()
    };
    let sidebar = window.app.sidebar_width().unwrap();
    assert_eq!(logo(0.0, title.x), 0, "not before the title");
    assert!(logo(sidebar - 40.0, sidebar) > 20, "at the end");
}
