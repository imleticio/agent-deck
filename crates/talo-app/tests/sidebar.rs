//! S1/S7: the sidebar and the data dir, through `App::new` and `App::update`, without a window.

use std::path::PathBuf;

use iced::Task;
use iced::futures::StreamExt;
use iced_runtime::Action;
use talo_app::{App, Message};
use talo_core::Core;
use tempfile::tempdir;

/// Runs a task the way iced would and feeds every message it produces back into `update`.
async fn run(app: &mut App, task: Task<Message>) {
    let mut pending = vec![task];
    while let Some(task) = pending.pop() {
        let Some(mut stream) = iced_runtime::task::into_stream(task) else {
            continue;
        };
        while let Some(action) = stream.next().await {
            if let Action::Output(message) = action {
                pending.push(app.update(message));
            }
        }
    }
}

async fn boot(dir: PathBuf) -> App {
    let (mut app, task) = App::new(Some(dir));
    run(&mut app, task).await;
    app
}

fn titles(conversations: &[talo_core::models::Conversation]) -> Vec<&str> {
    conversations.iter().map(|chat| chat.title.as_str()).collect()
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
    assert_eq!(talo_app::UNASSIGNED, "Sin proyecto");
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
    let prefix = format!("No se pudieron abrir los datos de Talo en {}: ", file.display());
    assert!(error.starts_with(&prefix), "error: {error}");
    assert!(app.sidebar().projects.is_empty());
    assert!(app.sidebar().unassigned.is_empty());
}

#[tokio::test]
async fn s1_without_a_data_dir_the_app_shows_the_error() {
    let (mut app, task) = App::new(None);
    run(&mut app, task).await;

    assert_eq!(app.error(), Some("No se encontró la carpeta de datos del usuario"));
    assert!(app.sidebar().projects.is_empty());
}

#[test]
fn s1_talo_data_dir_overrides_the_default_data_dir() {
    assert_eq!(
        talo_app::data_dir(Some("/tmp/talo-demo".into())),
        Some(PathBuf::from("/tmp/talo-demo"))
    );
}

#[test]
fn s1_without_talo_data_dir_the_default_data_dir_is_used() {
    assert_eq!(talo_app::data_dir(None), talo_core::default_data_dir());
}
