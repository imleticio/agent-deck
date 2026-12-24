//! HU #36: pinning and settling threads, stored with each one. Migration 007.

use std::time::{Duration, SystemTime};

use rusqlite::Connection;
use rusqlite::types::Value;
use talo_core::Core;
use talo_core::database::Database;
use talo_core::models::{Conversation, MessageRole, MessageStatus, Placement, RunResult};
use talo_core::services::thread_state::timestamp;
use tempfile::tempdir;

/// The schema version of this application.
const SCHEMA: u32 = 11;

const VERSION_6: [&str; 6] = [
    include_str!("../src/database/migrations/001_core.sql"),
    include_str!("../src/database/migrations/002_external_sessions.sql"),
    include_str!("../src/database/migrations/003_message_streaming_order.sql"),
    include_str!("../src/database/migrations/004_conversation_model.sql"),
    include_str!("../src/database/migrations/005_conversation_branch.sql"),
    include_str!("../src/database/migrations/006_seen_results.sql"),
];

async fn thread(core: &Core, title: &str) -> String {
    let chat = core.create_conversation(None, title.into(), None).await;
    chat.unwrap().id
}

async fn say(core: &Core, id: &str, role: MessageRole, status: MessageStatus) -> String {
    let (first, content) = match status {
        MessageStatus::Completed => (MessageStatus::Completed, "text"),
        _ => (MessageStatus::Streaming, ""),
    };
    let message = core.create_message(id.into(), role, content.into(), first).await;
    let message = message.unwrap().id;
    if status != first {
        core.update_message(message.clone(), "text".into(), status)
            .await
            .unwrap();
    }
    message
}

/// A message of mine and its reply.
async fn turn(core: &Core, id: &str, status: MessageStatus) {
    say(core, id, MessageRole::User, MessageStatus::Completed).await;
    say(core, id, MessageRole::Assistant, status).await;
}

async fn read(core: &Core, id: &str) -> Conversation {
    let one = core.get_conversation(id.into()).await.unwrap();
    let all = core.list_conversations(None).await.unwrap();
    let listed = all.into_iter().find(|thread| thread.id == id).unwrap();
    assert_eq!(format!("{listed:?}"), format!("{one:?}"));
    one
}

/// A time as the database can keep it.
fn now() -> SystemTime {
    let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH);
    SystemTime::UNIX_EPOCH + Duration::from_micros(now.unwrap().as_micros() as u64)
}

fn pinned(at: SystemTime) -> Placement {
    Placement {
        pinned_at: Some(at),
        ..Placement::default()
    }
}

fn settled(at: SystemTime) -> Placement {
    Placement {
        settled_at: Some(at),
        ..Placement::default()
    }
}

#[tokio::test]
async fn ca1_ca5_a_pin_and_a_settled_thread_survive_a_restart_and_are_not_activity() {
    let dir = tempdir().unwrap();
    let core = Core::initialize(dir.path().into()).unwrap();
    let (a, b, other) = (
        thread(&core, "a").await,
        thread(&core, "b").await,
        thread(&core, "other").await,
    );
    let before = [read(&core, &a).await, read(&core, &b).await];
    let untouched = format!("{:?}", read(&core, &other).await);
    let at = now();
    core.place_conversation(a.clone(), pinned(at)).await.unwrap();
    core.place_conversation(b.clone(), settled(at)).await.unwrap();
    drop(core);

    let core = Core::initialize(dir.path().into()).unwrap();
    let after = [read(&core, &a).await, read(&core, &b).await];
    assert_eq!(after[0].pinned_at.as_deref().map(timestamp), Some(at));
    assert_eq!(after[0].settled_at, None);
    assert_eq!(after[1].settled_at.as_deref().map(timestamp), Some(at));
    assert_eq!(after[1].pinned_at, None);
    for (before, after) in before.iter().zip(&after) {
        assert_eq!(before.updated_at, after.updated_at);
    }
    assert_eq!(format!("{:?}", read(&core, &other).await), untouched);

    // And back.
    for id in [&a, &b] {
        let nowhere = Placement::default();
        core.place_conversation(id.clone(), nowhere).await.unwrap();
        let thread = read(&core, id).await;
        assert_eq!((thread.pinned_at, thread.settled_at), (None, None));
    }
}

#[tokio::test]
async fn ca5_a_settled_thread_is_not_pinned() {
    let dir = tempdir().unwrap();
    let core = Core::initialize(dir.path().into()).unwrap();
    let id = thread(&core, "a").await;
    let both = Placement {
        settled_at: Some(now()),
        ..pinned(now())
    };
    core.place_conversation(id.clone(), both).await.unwrap();
    let thread = read(&core, &id).await;
    assert_eq!(thread.pinned_at, None);
    assert!(thread.settled_at.is_some());
}

#[tokio::test]
async fn ca1_ca2_a_settled_result_counts_as_seen_and_undoing_it_brings_it_back() {
    for (status, result) in [
        (MessageStatus::Completed, RunResult::Completed),
        (MessageStatus::Failed, RunResult::Failed),
    ] {
        let dir = tempdir().unwrap();
        let core = Core::initialize(dir.path().into()).unwrap();
        let id = thread(&core, "a").await;
        turn(&core, &id, status).await;
        assert_eq!(read(&core, &id).await.unseen, Some(result));

        core.place_conversation(id.clone(), settled(now())).await.unwrap();
        assert_eq!(read(&core, &id).await.unseen, None);
        let back = Placement::default();
        core.place_conversation(id.clone(), back).await.unwrap();
        assert_eq!(read(&core, &id).await.unseen, Some(result));

        // Moved back later it is not new any more, but its next result is.
        core.place_conversation(id.clone(), settled(now())).await.unwrap();
        let seen = Placement {
            seen_until: Some(now()),
            ..back
        };
        core.place_conversation(id.clone(), seen).await.unwrap();
        assert_eq!(read(&core, &id).await.unseen, None);
        turn(&core, &id, status).await;
        assert_eq!(read(&core, &id).await.unseen, Some(result));
    }
}

/// The write can come late, when another reply already ended.
#[tokio::test]
async fn ca4_moving_a_thread_back_does_not_see_what_comes_after() {
    let dir = tempdir().unwrap();
    let core = Core::initialize(dir.path().into()).unwrap();
    let id = thread(&core, "a").await;
    let seen = Placement {
        seen_until: Some(now()),
        ..Placement::default()
    };
    tokio::time::sleep(Duration::from_millis(2)).await;
    turn(&core, &id, MessageStatus::Completed).await;
    core.place_conversation(id.clone(), seen).await.unwrap();
    assert_eq!(read(&core, &id).await.unseen, Some(RunResult::Completed));
}

#[tokio::test]
async fn ca4_a_message_puts_a_settled_thread_back_and_reading_or_a_reply_does_not() {
    let dir = tempdir().unwrap();
    let core = Core::initialize(dir.path().into()).unwrap();
    let id = thread(&core, "a").await;
    turn(&core, &id, MessageStatus::Completed).await;
    core.place_conversation(id.clone(), settled(now())).await.unwrap();

    core.list_messages(id.clone()).await.unwrap();
    core.mark_seen(id.clone()).await.unwrap();
    say(&core, &id, MessageRole::Assistant, MessageStatus::Completed).await;
    assert!(read(&core, &id).await.settled_at.is_some());

    say(&core, &id, MessageRole::User, MessageStatus::Completed).await;
    let thread = read(&core, &id).await;
    assert_eq!(thread.settled_at, None);
    assert_eq!(thread.unseen, None, "what it had was seen");
    say(&core, &id, MessageRole::Assistant, MessageStatus::Failed).await;
    assert_eq!(read(&core, &id).await.unseen, Some(RunResult::Failed));

    // A pin stays.
    core.place_conversation(id.clone(), pinned(now())).await.unwrap();
    say(&core, &id, MessageRole::User, MessageStatus::Completed).await;
    let thread = read(&core, &id).await;
    assert!(thread.pinned_at.is_some());
    // And a message in a thread that is not settled does not see what it had.
    assert_eq!(thread.unseen, Some(RunResult::Failed));
}

#[tokio::test]
async fn ca1_a_thread_that_is_gone_cannot_be_placed() {
    let dir = tempdir().unwrap();
    let core = Core::initialize(dir.path().into()).unwrap();
    let missing = uuid::Uuid::new_v4().to_string();
    let place = |id: String| core.place_conversation(id, Placement::default());
    assert_eq!(place(missing).await.unwrap_err().kind, "not_found");
    assert_eq!(place("no id".into()).await.unwrap_err().kind, "validation");
}

/// Every value of every row of every table of version 6, in the order of its columns.
fn rows(connection: &Connection) -> Vec<Vec<Value>> {
    let mut rows = Vec::new();
    for (table, columns) in [
        ("projects", 5),
        ("conversations", 10),
        ("messages", 8),
        ("external_sessions", 5),
    ] {
        let mut statement = connection
            .prepare(&format!("SELECT * FROM {table} ORDER BY id"))
            .unwrap();
        let found = statement.query_map([], |row| {
            (0..columns).map(|index| row.get(index)).collect::<Result<Vec<Value>, _>>()
        });
        rows.extend(found.unwrap().map(Result::unwrap));
    }
    rows
}

#[tokio::test]
async fn ca5_a_version_6_database_keeps_every_thread_and_message_and_places_none() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("talo.db");
    let connection = Connection::open(&path).unwrap();
    for migration in VERSION_6 {
        connection.execute_batch(migration).unwrap();
    }
    connection
        .execute_batch(
            "PRAGMA user_version = 6;
             INSERT INTO projects VALUES ('p', 'Api', 'x', 'a', 'b');
             INSERT INTO conversations VALUES
               ('done', 'p', 'Done', 'a', 'b', 'anthropic', 'opus', '/dev/api', 'main', 0),
               ('seen', NULL, 'Seen', 'a', 'c', NULL, NULL, NULL, NULL, 2);
             INSERT INTO external_sessions VALUES ('s', 'done', 'claude', 'session-1', 'a');
             INSERT INTO messages VALUES
               ('1', 'done', 1, 'user', 'hi', 'completed', 'a', 'a'),
               ('2', 'done', 2, 'assistant', 'hello', 'completed', 'a', 'a'),
               ('3', 'seen', 1, 'user', 'hi', 'completed', 'a', 'a'),
               ('4', 'seen', 2, 'assistant', '', 'failed', 'a', 'a');",
        )
        .unwrap();
    let before = rows(&connection);
    assert_eq!(before.len(), 8);
    drop(connection);

    // Opened twice: it migrates once.
    for _ in 0..2 {
        let core = Core::initialize(dir.path().into()).unwrap();
        let threads = core.list_conversations(None).await.unwrap();
        let results: Vec<_> = threads.iter().map(|thread| thread.unseen).collect();
        assert_eq!(results, [Some(RunResult::Completed), None]);
        assert!(threads.iter().all(|t| t.pinned_at.is_none() && t.settled_at.is_none()));
        assert_eq!(threads[0].branch.as_deref(), Some("main"));
        assert_eq!(threads[0].agent_id.as_deref(), Some("claude"));
        let connection = Connection::open(&path).unwrap();
        assert_eq!(rows(&connection), before);
        let version: u32 = connection
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .unwrap();
        assert_eq!(version, SCHEMA);
    }
}

#[test]
fn ca5_every_older_version_opens_with_nothing_placed() {
    for version in 0..=6 {
        let dir = tempdir().unwrap();
        let connection = Connection::open(dir.path().join("talo.db")).unwrap();
        for migration in &VERSION_6[..version] {
            connection.execute_batch(migration).unwrap();
        }
        connection.pragma_update(None, "user_version", version as u32).unwrap();
        if version > 0 {
            let thread = "INSERT INTO conversations (id, title, created_at, updated_at) \
                VALUES ('t', 'T', 'a', 'a')";
            connection.execute(thread, []).unwrap();
        }
        drop(connection);
        for _ in 0..2 {
            let db = Database::initialize(dir.path()).unwrap();
            let threads = db.list_conversations(None).unwrap();
            assert_eq!(threads.len(), usize::from(version > 0), "version {version}");
            assert!(threads.iter().all(|t| t.pinned_at.is_none() && t.settled_at.is_none()));
        }
    }
}

#[tokio::test]
async fn ca6_renaming_trims_and_is_not_activity_also_while_it_works() {
    let dir = tempdir().unwrap();
    let core = Core::initialize(dir.path().into()).unwrap();
    let id = thread(&core, "Before").await;
    core.place_conversation(id.clone(), pinned(now())).await.unwrap();
    turn(&core, &id, MessageStatus::Streaming).await;
    let before = read(&core, &id).await;
    tokio::time::sleep(Duration::from_millis(2)).await;

    let title = "  Login redirect  ".to_owned();
    let renamed = core.rename_conversation(id.clone(), title).await.unwrap();
    assert_eq!(renamed.title, "Login redirect");
    let expected = Conversation {
        title: "Login redirect".into(),
        ..before
    };
    assert_eq!(format!("{renamed:?}"), format!("{expected:?}"));

    let empty = core.rename_conversation(id.clone(), "   ".into()).await;
    assert_eq!(empty.unwrap_err().kind, "validation");
    assert_eq!(format!("{:?}", read(&core, &id).await), format!("{expected:?}"));
}
