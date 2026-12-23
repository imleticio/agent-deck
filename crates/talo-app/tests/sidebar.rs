//! S1/S7: the sidebar and the data dir, through `App::new` and `App::update`, without a window.

mod common;

use std::path::PathBuf;

use common::{boot, run};
use iced::Task;
use talo_app::{App, Message};
use talo_core::Core;
use tempfile::tempdir;

fn titles(conversations: &[talo_core::models::Conversation]) -> Vec<&str> {
    conversations
        .iter()
        .map(|chat| chat.title.as_str())
        .collect()
}

#[tokio::test]
async fn s1_sidebar_lists_projects_with_their_conversations_and_the_rest_under_sin_proyecto() {
    let dir = tempdir().unwrap();
    let core = Core::initialize(dir.path().to_path_buf()).unwrap();
    let api = core.create_project("api".into(), None).await.unwrap();
    let web = core.create_project("web".into(), None).await.unwrap();
    let empty = core.create_project("vacío".into(), None).await.unwrap();
    for (project, title) in [
        (Some(&api), "api 1"),
        (None, "suelta 1"),
        (Some(&web), "web 1"),
        (Some(&api), "api 2"),
        (None, "suelta 2"),
    ] {
        core.create_conversation(project.map(|p| p.id.clone()), title.into(), None)
            .await
            .unwrap();
    }

    let app = boot(dir.path().to_path_buf()).await;

    assert_eq!(app.error(), None);
    let sidebar = app.sidebar();
    let projects: Vec<(&str, Vec<&str>)> = sidebar
        .projects
        .iter()
        .map(|entry| (entry.project.name.as_str(), titles(&entry.conversations)))
        .collect();
    assert_eq!(
        projects,
        vec![
            ("api", vec!["api 1", "api 2"]),
            ("web", vec!["web 1"]),
            ("vacío", vec![]),
        ]
    );
    assert_eq!(sidebar.projects[2].project.id, empty.id);
    assert_eq!(titles(&sidebar.unassigned), vec!["suelta 1", "suelta 2"]);
}

#[tokio::test]
async fn s1_an_empty_data_dir_gives_an_empty_sidebar() {
    let dir = tempdir().unwrap();
    let app = boot(dir.path().join("nuevo")).await;

    assert_eq!(app.error(), None);
    assert!(app.sidebar().projects.is_empty());
    assert!(app.sidebar().unassigned.is_empty());
    assert!(dir.path().join("nuevo").join("talo.db").is_file());
}

#[tokio::test]
async fn s1_a_data_dir_that_cannot_be_opened_shows_the_error_instead_of_panicking() {
    let dir = tempdir().unwrap();
    let file = dir.path().join("archivo");
    std::fs::write(&file, "no soy una carpeta").unwrap();

    let app = boot(file.clone()).await;

    let error = app.error().expect("the app shows an error");
    let prefix = format!(
        "Could not open agent-deck's data in {}: ",
        file.display()
    );
    assert!(error.starts_with(&prefix), "error: {error}");
    assert!(app.sidebar().projects.is_empty());
    assert!(app.sidebar().unassigned.is_empty());
}

#[tokio::test]
async fn s1_without_a_data_dir_the_app_shows_the_error() {
    let (mut app, task) = App::new(None);
    run(&mut app, task).await;

    assert_eq!(app.error(), Some("The user data folder was not found"));
    assert!(app.sidebar().projects.is_empty());
}

#[test]
fn s1_agent_deck_data_dir_overrides_the_default_data_dir() {
    assert_eq!(
        talo_app::data_dir(Some("/tmp/talo-demo".into())),
        Some(PathBuf::from("/tmp/talo-demo"))
    );
}

#[test]
fn s1_without_agent_deck_data_dir_the_default_data_dir_is_used() {
    assert_eq!(talo_app::data_dir(None), talo_core::default_data_dir());
}

#[tokio::test]
async fn hu27_ca8_a_sidebar_that_cannot_be_read_says_so_in_english() {
    let dir = tempdir().unwrap();
    let core = Core::initialize(dir.path().to_path_buf()).unwrap();
    for file in std::fs::read_dir(dir.path()).unwrap() {
        let path = file.unwrap().path();
        if path.is_file() {
            std::fs::write(path, "this is not a database ".repeat(1000)).unwrap();
        }
    }
    let error = talo_app::load_sidebar(core).await.unwrap_err();
    assert!(
        error.starts_with("Could not load the sidebar: "),
        "error: {error}"
    );
}

#[tokio::test]
async fn s1_a_failed_sidebar_reload_keeps_the_open_chat_and_clears_on_the_next_load() {
    let dir = tempdir().unwrap();
    let core = Core::initialize(dir.path().to_path_buf()).unwrap();
    let chat = core
        .create_conversation(None, "Abierta".into(), None)
        .await
        .unwrap();
    let mut app = boot(dir.path().to_path_buf()).await;
    let open = app.update(Message::Open(chat.id.clone()));
    run(&mut app, open).await;

    let _ = app.update(Message::SidebarLoaded(Err(
        "Could not load the sidebar: disco lleno".into(),
    )));

    assert_eq!(app.error(), None);
    assert_eq!(
        app.sidebar_error(),
        Some("Could not load the sidebar: disco lleno")
    );
    assert_eq!(app.chat().unwrap().conversation.id, chat.id);
    assert_eq!(app.sidebar().unassigned.len(), 1);

    let reload = Task::perform(talo_app::load_sidebar(core.clone()), Message::SidebarLoaded);
    run(&mut app, reload).await;
    assert_eq!(app.sidebar_error(), None);
    assert_eq!(app.chat().unwrap().conversation.id, chat.id);
}
