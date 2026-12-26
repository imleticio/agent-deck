//! HU #29: agent-deck's first start copies Talo's data, says so when it cannot, uses its own name
//! and variables, and lets one process at a time use a data folder. Every folder is temporary, and
//! the processes started here get a temporary `HOME`; none of them opens a window.

mod common;

use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::time::{Duration, Instant};

use common::run;
use iced::futures::StreamExt;
use iced::{Size, window};
use iced_runtime::Action;
use iced_test::Simulator;
use iced_test::selector::Candidate;
use talo_app::instance::Instance;
use talo_app::startup::{self, Folders, Start, Startup};
use talo_app::{App, Message, background};
use talo_core::Core;
use talo_core::models::{MessageRole, MessageStatus};
use tempfile::{TempDir, tempdir};

const APP: &str = env!("CARGO_BIN_EXE_agent-deck");
const NOT_CHANGED: &str = "Talo's data was not changed.";

/// Talo's folder with two chats, and agent-deck's, not created yet.
async fn folders() -> (TempDir, PathBuf, PathBuf) {
    let root = tempdir().unwrap();
    let (talo, own) = (
        root.path().join("app.talo.desktop"),
        root.path().join("agent-deck"),
    );
    let core = Core::initialize(talo.clone()).unwrap();
    let project = core.create_project("Api".into(), None).await.unwrap();
    for (project, title) in [(Some(project.id), "Fix the login"), (None, "Loose chat")] {
        core.create_conversation(project, title.into(), None)
            .await
            .unwrap();
    }
    drop(core);
    // Talo's schema stops at version 5.
    rusqlite::Connection::open(talo.join("talo.db"))
        .unwrap()
        .execute_batch(
            "DROP INDEX conversations_side_of;
             ALTER TABLE conversations DROP COLUMN side_of;
             ALTER TABLE conversations DROP COLUMN terminal_agent;
             ALTER TABLE conversations DROP COLUMN terminal_end;
             DROP TABLE thread_links;
             DROP TABLE project_scripts;
             ALTER TABLE conversations DROP COLUMN seen_sequence;
             ALTER TABLE conversations DROP COLUMN pinned_at;
             ALTER TABLE conversations DROP COLUMN settled_at;
             ALTER TABLE conversations DROP COLUMN chosen_provider_id;
             ALTER TABLE conversations DROP COLUMN chosen_model_id;
             ALTER TABLE conversations DROP COLUMN chosen_effort;
             ALTER TABLE conversations DROP COLUMN permission_level;
             ALTER TABLE messages DROP COLUMN model_id;
             DROP INDEX projects_root_path;
             ALTER TABLE projects DROP COLUMN root_path;
             DROP TABLE turn_requests;
             DROP TABLE turn_items;
             DROP TABLE turns;
             PRAGMA user_version = 5;",
        )
        .unwrap();
    (root, talo, own)
}

fn start(own: &Path, talo: Option<&Path>) -> Startup {
    match startup::start(Folders {
        own: Some(own.to_owned()),
        talo: talo.map(Path::to_owned),
    }) {
        Start::Open(startup) => startup,
        Start::AlreadyRunning => panic!("{} is free", own.display()),
    }
}

/// The app of `startup` with its startup tasks run. The requests of other processes never end, so
/// they are left out.
async fn boot(startup: &Startup) -> App {
    let (mut app, task) = App::from_startup(startup, false);
    let Some(mut stream) = iced_runtime::task::into_stream(task) else {
        return app;
    };
    while let Ok(Some(action)) =
        tokio::time::timeout(Duration::from_millis(500), stream.next()).await
    {
        if let Action::Output(message) = action {
            let task = app.update(message);
            run(&mut app, task).await;
        }
    }
    app
}

fn chats(app: &App) -> Vec<String> {
    let mut titles: Vec<String> = app
        .sidebar()
        .recent_chats()
        .iter()
        .map(|chat| chat.title.clone())
        .collect();
    titles.sort();
    titles
}

fn screen(app: &App) -> Simulator<'_, Message> {
    Simulator::with_size(
        iced::Settings::default(),
        Size::new(1100.0, 700.0),
        app.view(),
    )
}

/// Whether a text of the window contains `part`.
fn shows(app: &App, part: &'static str) -> bool {
    screen(app)
        .find(move |candidate: Candidate<'_>| {
            matches!(candidate, Candidate::Text { content, .. } if content.contains(part))
                .then_some(())
        })
        .is_ok()
}

async fn click(app: &mut App, label: &str) {
    let mut screen = screen(app);
    screen.click(label).unwrap();
    let messages: Vec<Message> = screen.into_messages().collect();
    for message in messages {
        let task = app.update(message);
        run(app, task).await;
    }
}

/// Puts a broken database in Talo's folder and returns the good one's bytes.
fn break_talo(talo: &Path) -> Vec<u8> {
    let good = fs::read(talo.join("talo.db")).unwrap();
    fs::write(talo.join("talo.db"), "not a database ".repeat(99)).unwrap();
    good
}

#[tokio::test]
async fn ca1_the_first_start_shows_talos_chats() {
    let (_root, talo, own) = folders().await;
    let app = boot(&start(&own, Some(&talo))).await;
    assert_eq!(app.error(), None);
    assert_eq!(chats(&app), ["Fix the login", "Loose chat"]);
    assert_eq!(app.sidebar().projects[0].project.name, "Api");
    assert!(own.join("talo.db").is_file());
}

#[tokio::test]
async fn ca3_the_copied_image_is_the_one_in_use() {
    let (_root, talo, own) = folders().await;
    fs::create_dir(talo.join("backgrounds")).unwrap();
    fs::write(talo.join("backgrounds/haze-1-2.png"), "image").unwrap();
    let preference = background::Preference {
        image_path: Some(talo.join("backgrounds/haze-1-2.png").display().to_string()),
        ..background::Preference::default()
    };
    background::save(&talo, &preference).unwrap();

    let app = boot(&start(&own, Some(&talo))).await;

    let image = own.join("backgrounds/haze-1-2.png");
    assert_eq!(app.background_image(), image.to_str());
    assert!(image.is_file());
}

#[tokio::test]
async fn ca4_a_later_start_copies_nothing_and_without_talo_the_app_starts_empty() {
    let (_root, talo, own) = folders().await;
    drop(start(&own, Some(&talo)));
    Core::initialize(talo.clone())
        .unwrap()
        .create_conversation(None, "New in Talo".into(), None)
        .await
        .unwrap();
    let app = boot(&start(&own, Some(&talo))).await;
    assert_eq!(chats(&app), ["Fix the login", "Loose chat"]);

    let root = tempdir().unwrap();
    let app = boot(&start(
        &root.path().join("agent-deck"),
        Some(&root.path().join("app.talo.desktop")),
    ))
    .await;
    assert_eq!((app.error(), app.notice()), (None, None));
    assert!(chats(&app).is_empty());
    assert!(!shows(&app, "Talo"));
}

#[tokio::test]
async fn ca5_a_failed_copy_says_why_and_retry_copies_again() {
    let (_root, talo, own) = folders().await;
    let good = break_talo(&talo);
    let startup = start(&own, Some(&talo));
    let mut app = boot(&startup).await;

    let message = "Could not copy Talo's data: talo.db: file is not a database. \
                   Talo's data was not changed.";
    assert!(shows(&app, message));
    assert!(!own.join("talo.db").exists());

    // Still broken: the same screen again.
    click(&mut app, "Retry").await;
    assert!(shows(&app, message));
    assert!(!own.join("talo.db").exists());

    fs::write(talo.join("talo.db"), good).unwrap();
    click(&mut app, "Retry").await;
    assert!(!shows(&app, NOT_CHANGED));
    assert_eq!(chats(&app), ["Fix the login", "Loose chat"]);
}

#[tokio::test]
async fn ca5_start_empty_opens_an_empty_app_for_good() {
    let (_root, talo, own) = folders().await;
    let good = break_talo(&talo);
    let broken = fs::read(talo.join("talo.db")).unwrap();
    let startup = start(&own, Some(&talo));
    let mut app = boot(&startup).await;

    click(&mut app, "Start empty").await;

    assert!(!shows(&app, NOT_CHANGED));
    assert_eq!(app.error(), None);
    assert!(chats(&app).is_empty());
    assert_eq!(fs::read(talo.join("talo.db")).unwrap(), broken);

    // The choice stays: the next start does not copy either.
    drop((app, startup));
    fs::write(talo.join("talo.db"), good).unwrap();
    assert!(chats(&boot(&start(&own, Some(&talo))).await).is_empty());
}

#[tokio::test]
async fn ca5_while_it_copies_again_the_buttons_wait() {
    let (_root, talo, own) = folders().await;
    let good = break_talo(&talo);
    let startup = start(&own, Some(&talo));
    let mut app = boot(&startup).await;
    fs::write(talo.join("talo.db"), good).unwrap();

    let copy = app.update(Message::Startup(startup::Message::RetryCopy));
    for label in ["Retry", "Start empty"] {
        let mut screen = screen(&app);
        screen.click(label).unwrap();
        assert_eq!(screen.into_messages().count(), 0, "{label}");
    }
    let _ = app.update(Message::Startup(startup::Message::StartEmpty));
    assert!(!own.join("talo.db").exists());

    run(&mut app, copy).await;
    assert_eq!(chats(&app), ["Fix the login", "Loose chat"]);
}

#[test]
fn ca6_the_window_is_named_talo_and_the_program_agent_deck() {
    assert_eq!(talo_app::TITLE, "Talo");
    assert_eq!(Path::new(APP).file_name().unwrap(), "agent-deck");
}

#[tokio::test]
async fn ca6_settings_names_the_app_talo() {
    let root = tempdir().unwrap();
    let mut app = boot(&start(root.path(), None)).await;
    let task = app.update(Message::OpenSettings);
    run(&mut app, task).await;
    assert!(shows(&app, "Talo"));
    assert!(!shows(&app, "agent-deck"));
}

#[tokio::test]
async fn ca6_data_that_cannot_be_opened_names_talo_and_the_folder() {
    let root = tempdir().unwrap();
    // The folder itself cannot be used, so it cannot be locked.
    let file = root.path().join("file");
    fs::write(&file, "not a folder").unwrap();
    // Its database is a broken one of its own: Talo's is not copied over it.
    let own = root.path().join("own");
    fs::create_dir(&own).unwrap();
    fs::write(own.join("talo.db"), "not a database ".repeat(99)).unwrap();
    for (folder, reason) in [(&file, "File exists"), (&own, "file is not a database")] {
        let app = boot(&start(folder, None)).await;
        let error = app.error().unwrap();
        let prefix = format!("Could not open Talo's data in {}: ", folder.display());
        assert!(
            error.starts_with(&prefix) && error.contains(reason),
            "{error}"
        );
        assert!(shows(&app, "Could not open Talo's data in "));
    }
}

#[test]
fn ca7_the_data_folder_variable_never_copies_talos_data() {
    let own = || Some("/tmp/demo".into());
    let demo = Folders {
        own: Some("/tmp/demo".into()),
        talo: None,
    };
    assert_eq!(Folders::from_env(own(), None).unwrap(), demo);
    // With both, the new one counts.
    assert_eq!(
        Folders::from_env(own(), Some("/tmp/old".into())).unwrap(),
        demo
    );

    let default = Folders::from_env(None, None).unwrap();
    assert!(default.own.unwrap().ends_with("agent-deck"));
    assert!(default.talo.unwrap().ends_with("app.talo.desktop"));

    assert_eq!(
        Folders::from_env(None, Some("/tmp/demo".into())).unwrap_err(),
        "TALO_DATA_DIR is no longer used. Use AGENT_DECK_DATA_DIR."
    );
}

/// Runs the app with only `variables` and a temporary `HOME`; it must end by itself.
fn app(home: &Path, variables: &[(&str, &Path)]) -> Output {
    let mut child = Command::new(APP)
        .env_clear()
        .env("HOME", home)
        .envs(variables.iter().copied())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let limit = Instant::now() + Duration::from_secs(20);
    while child.try_wait().unwrap().is_none() {
        if Instant::now() > limit {
            child.kill().unwrap();
            panic!("the app did not end");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    child.wait_with_output().unwrap()
}

#[test]
fn ca7_with_only_talos_variable_the_app_does_not_open() {
    let home = tempdir().unwrap();
    let demo = home.path().join("demo");

    let output = app(home.path(), &[("TALO_DATA_DIR", &demo)]);

    assert_eq!(output.status.code(), Some(2));
    assert_eq!(
        String::from_utf8(output.stderr).unwrap(),
        "TALO_DATA_DIR is no longer used. Use AGENT_DECK_DATA_DIR.\n"
    );
    // Neither the old folder nor the real ones were touched.
    assert_eq!(fs::read_dir(home.path()).unwrap().count(), 0);
}

fn assert_already_running(output: &Output) {
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "Talo is already running.\n"
    );
    assert_eq!(String::from_utf8_lossy(&output.stderr), "");
}

#[tokio::test]
async fn ca8_a_second_process_ends_and_the_first_ones_reply_goes_on() {
    let home = tempdir().unwrap();
    let demo = home.path().join("demo");
    let first = start(&demo, None);
    let mut requests = Box::pin(first.instance.as_ref().unwrap().requests());
    let core = Core::initialize(demo.clone()).unwrap();
    let chat = core
        .create_conversation(None, "Running".into(), None)
        .await
        .unwrap();
    let reply = core
        .create_message(
            chat.id.clone(),
            MessageRole::Assistant,
            "Hel".into(),
            MessageStatus::Streaming,
        )
        .await
        .unwrap();

    assert_already_running(&app(home.path(), &[("AGENT_DECK_DATA_DIR", &demo)]));

    // It asked for the first one's window.
    tokio::time::timeout(Duration::from_secs(5), requests.next())
        .await
        .expect("the first process is told")
        .unwrap();
    let messages = core.list_messages(chat.id.clone()).await.unwrap();
    assert_eq!(messages[0].status, MessageStatus::Streaming);
    let reply = core
        .update_message(reply.id, "Hello".into(), MessageStatus::Completed)
        .await
        .unwrap();
    assert_eq!(reply.status, MessageStatus::Completed);
}

/// Not a test: the first process of the one below, which kills it.
#[test]
#[ignore = "run by ca8_after_a_kill_the_folder_is_free_again"]
fn hold_a_folder() {
    let Some(folder) = std::env::var_os("HOLD_FOLDER") else {
        return;
    };
    let _first = start(Path::new(&folder), None);
    println!("holding");
    std::thread::sleep(Duration::from_secs(60));
}

fn holder(folder: &Path) -> Child {
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "hold_a_folder", "--ignored", "--nocapture"])
        .env("HOLD_FOLDER", folder)
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let lines = BufReader::new(child.stdout.take().unwrap()).lines();
    let holding = lines
        .map_while(Result::ok)
        .any(|line| line.contains("holding"));
    assert!(holding);
    child
}

#[test]
fn ca8_after_a_kill_the_folder_is_free_again() {
    let home = tempdir().unwrap();
    let demo = home.path().join("demo");
    let mut first = holder(&demo);
    assert_already_running(&app(home.path(), &[("AGENT_DECK_DATA_DIR", &demo)]));

    first.kill().unwrap();
    first.wait().unwrap();

    let next = start(&demo, None);
    let mut requests = Box::pin(next.instance.as_ref().unwrap().requests());
    assert_already_running(&app(home.path(), &[("AGENT_DECK_DATA_DIR", &demo)]));
    assert!(iced::futures::executor::block_on(requests.next()).is_some());
}

#[test]
fn ca8_two_folders_can_be_used_at_the_same_time() {
    let home = tempdir().unwrap();
    let (one, other) = (home.path().join("one"), home.path().join("other"));
    let mut first = holder(&one);
    let second = start(&other, None);
    assert_eq!(second.data_dir(), Some(other.as_path()));
    first.kill().unwrap();
    first.wait().unwrap();
}

/// A socket's path has a system limit (104 bytes on macOS) that the folder's may pass.
#[test]
fn ca8_the_first_process_is_told_in_a_folder_with_a_long_path_too() {
    let home = tempdir().unwrap();
    let long = home.path().join("long".repeat(40));
    let first = Instance::claim(&long).unwrap().unwrap();
    let mut requests = Box::pin(first.requests());

    assert_already_running(&app(home.path(), &[("AGENT_DECK_DATA_DIR", &long)]));

    assert!(iced::futures::executor::block_on(requests.next()).is_some());
}

#[tokio::test]
async fn ca8_a_request_acts_on_the_window_once_it_is_open() {
    let root = tempdir().unwrap();
    let mut app = boot(&start(root.path(), None)).await;
    let request = || Message::Startup(startup::Message::BringToFront);

    assert!(iced_runtime::task::into_stream(app.update(request())).is_none());

    let _ = app.update(Message::WindowOpened(window::Id::unique()));
    let mut stream = iced_runtime::task::into_stream(app.update(request())).unwrap();
    assert!(matches!(stream.next().await, Some(Action::Window(_))));
}
