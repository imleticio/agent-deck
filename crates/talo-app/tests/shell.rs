//! HU #15 S3 (CA3): the app-shell sidebar state, through `App::update`, without a window.

mod common;

use common::{boot, run};
use talo_app::{App, Message, ProjectEntry, Sidebar};
use talo_core::models::{Conversation, Project};
use tempfile::tempdir;

async fn send(app: &mut App, message: Message) {
    let task = app.update(message);
    run(app, task).await;
}

fn conversation(id: &str, project_id: Option<&str>, updated_at: &str) -> Conversation {
    Conversation {
        id: id.into(),
        project_id: project_id.map(str::to_owned),
        title: id.into(),
        created_at: "2026-12-01T00:00:00.000000Z".into(),
        updated_at: updated_at.into(),
        last_provider_id: None,
        last_model_id: None,
        repository_path: None,
        branch: None,
        agent_id: None,
        unseen: None,
        pinned_at: None,
        settled_at: None,
        model: None,
        permission: Default::default(),
        terminal: None,
    }
}

fn project(id: &str) -> Project {
    Project {
        id: id.into(),
        name: id.into(),
        description: None,
        created_at: "2026-12-01T00:00:00.000000Z".into(),
        updated_at: "2026-12-01T00:00:00.000000Z".into(),
        root_path: None,
    }
}

#[tokio::test]
async fn s3_the_sidebar_starts_visible_and_its_button_hides_and_shows_it() {
    let dir = tempdir().unwrap();
    let mut app = boot(dir.path().to_path_buf()).await;

    assert!(app.sidebar_width().is_some());
    send(&mut app, Message::ToggleSidebar).await;
    assert!(!app.sidebar_width().is_some());
    send(&mut app, Message::ToggleSidebar).await;
    assert!(app.sidebar_width().is_some());
}

#[tokio::test]
async fn s3_recent_chats_lists_every_conversation_newest_first() {
    let dir = tempdir().unwrap();
    let mut app = boot(dir.path().to_path_buf()).await;
    let sidebar = Sidebar {
        projects: vec![ProjectEntry {
            project: project("api"),
            conversations: vec![
                conversation("api viejo", Some("api"), "2026-12-01T10:00:00.000000Z"),
                conversation("api nuevo", Some("api"), "2026-12-03T10:00:00.000000Z"),
            ],
        }],
        unassigned: vec![
            conversation("suelta", None, "2026-12-02T10:00:00.000000Z"),
            conversation("suelta empate", None, "2026-12-01T10:00:00.000000Z"),
        ],
    };

    send(&mut app, Message::SidebarLoaded(Ok(sidebar))).await;

    let recent: Vec<&str> = app
        .sidebar()
        .recent_chats()
        .iter()
        .map(|chat| chat.id.as_str())
        .collect();
    // Same `updated_at`: the load order (projects first) stays.
    assert_eq!(
        recent,
        vec!["api nuevo", "suelta", "api viejo", "suelta empate"]
    );
}

#[test]
fn s3_long_titles_are_truncated_with_an_ellipsis() {
    assert_eq!(
        talo_app::truncate("Terminal con libghostty", 20),
        "Terminal con libgho…"
    );
    assert_eq!(
        talo_app::truncate("Extraer talo-core", 20),
        "Extraer talo-core"
    );
    // Exactly the limit: unchanged.
    assert_eq!(
        talo_app::truncate("12345678901234567890", 20),
        "12345678901234567890"
    );
    // Counted in characters, not bytes; no space before the ellipsis.
    assert_eq!(talo_app::truncate("añoñoño ñandú", 9), "añoñoño…");
}

#[tokio::test]
async fn s3_the_agent_status_line_follows_the_startup_check() {
    let dir = tempdir().unwrap();
    let mut app = boot(dir.path().to_path_buf()).await;
    assert_eq!(app.agent_label(), "Claude · checking");

    send(&mut app, Message::AgentStatus(None)).await;
    assert_eq!(app.agent_label(), "Claude · ready");

    send(
        &mut app,
        Message::AgentStatus(Some("Claude is not available: sin PATH".into())),
    )
    .await;
    assert_eq!(app.agent_label(), "Claude · error");
}

#[tokio::test]
async fn the_agent_is_only_mentioned_while_it_is_not_ready() {
    let dir = tempdir().unwrap();
    let mut app = boot(dir.path().to_path_buf()).await;
    assert_eq!(app.agent_note(), None, "it has just started");
    send(&mut app, Message::AgentSlow).await;
    assert_eq!(app.agent_note().unwrap(), "Claude · checking");
    send(&mut app, Message::AgentStatus(None)).await;
    assert_eq!(app.agent_note(), None);
    let missing = "Claude is not available: sin PATH";
    send(&mut app, Message::AgentStatus(Some(missing.into()))).await;
    assert_eq!(app.agent_note().unwrap(), "Claude · error");
}

#[test]
fn s3_a_click_on_a_project_selects_it_and_a_second_click_selects_no_project() {
    assert!(matches!(
        talo_app::project_click("api", None),
        Message::SelectProject(Some(id)) if id == "api"
    ));
    assert!(matches!(
        talo_app::project_click("api", Some("web")),
        Message::SelectProject(Some(id)) if id == "api"
    ));
    assert!(matches!(
        talo_app::project_click("api", Some("api")),
        Message::SelectProject(None)
    ));
}
