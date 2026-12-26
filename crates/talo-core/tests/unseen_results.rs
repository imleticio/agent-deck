//! HU #6 CA6 and CA7: which results were not seen yet, stored with each thread. Migration 006, and with HU #36
//! migration 007.

use rusqlite::Connection;
use talo_core::Core;
use talo_core::database::Database;
use talo_core::models::{Conversation, MessageRole, MessageStatus, RunResult};
use talo_core::services::persistence as service;
use tempfile::tempdir;

const VERSION_5: [&str; 5] = [
    include_str!("../src/database/migrations/001_core.sql"),
    include_str!("../src/database/migrations/002_external_sessions.sql"),
    include_str!("../src/database/migrations/003_message_streaming_order.sql"),
    include_str!("../src/database/migrations/004_conversation_model.sql"),
    include_str!("../src/database/migrations/005_conversation_branch.sql"),
];

/// A thread with my message and a reply with `status`.
fn thread(db: &Database, title: &str, status: MessageStatus) -> String {
    let id = service::create_conversation(db, None, title.into())
        .unwrap()
        .id;
    turn(db, &id, status);
    id
}

/// The id of the reply of one more turn.
fn turn(db: &Database, id: &str, status: MessageStatus) -> String {
    let mine = MessageStatus::Completed;
    service::create_message(db, id.into(), MessageRole::User, "hi".into(), mine).unwrap();
    let reply = service::create_message(
        db,
        id.into(),
        MessageRole::Assistant,
        String::new(),
        MessageStatus::Streaming,
    )
    .unwrap();
    if status != MessageStatus::Streaming {
        service::update_message(db, reply.id.clone(), "hello".into(), status).unwrap();
    }
    reply.id
}

fn unseen(db: &Database, id: &str) -> Option<RunResult> {
    let one = service::get_conversation(db, id.into()).unwrap().unseen;
    let listed: Vec<Conversation> = service::list_conversations(db, None).unwrap();
    let listed = listed.iter().find(|thread| thread.id == id).unwrap();
    assert_eq!(listed.unseen, one, "the list and the thread agree");
    one
}

#[test]
fn ca7_only_a_completed_or_failed_reply_is_a_result_and_it_survives_a_restart() {
    let dir = tempdir().unwrap();
    let db = Database::initialize(dir.path()).unwrap();
    let empty = service::create_conversation(&db, None, "empty".into())
        .unwrap()
        .id;
    let done = thread(&db, "done", MessageStatus::Completed);
    let failed = thread(&db, "failed", MessageStatus::Failed);
    let stopped = thread(&db, "stopped", MessageStatus::Interrupted);
    let cut = thread(&db, "cut", MessageStatus::Streaming);
    // An older result does not show behind a reply that was cut.
    let done_then_stopped = thread(&db, "both", MessageStatus::Completed);
    turn(&db, &done_then_stopped, MessageStatus::Interrupted);

    for db in [db, Database::initialize(dir.path()).unwrap()] {
        assert_eq!(unseen(&db, &empty), None);
        assert_eq!(unseen(&db, &done), Some(RunResult::Completed));
        assert_eq!(unseen(&db, &failed), Some(RunResult::Failed));
        assert_eq!(unseen(&db, &stopped), None);
        assert_eq!(unseen(&db, &cut), None);
        assert_eq!(unseen(&db, &done_then_stopped), None);
    }
}

#[tokio::test]
async fn ca6_a_seen_result_stays_seen_after_a_restart_until_the_next_one() {
    let dir = tempdir().unwrap();
    let core = Core::initialize(dir.path().into()).unwrap();
    let id = thread(core.database(), "a", MessageStatus::Completed);
    let other = thread(core.database(), "b", MessageStatus::Completed);
    let before = core.get_conversation(id.clone()).await.unwrap();

    core.mark_seen(id.clone()).await.unwrap();

    let after = core.get_conversation(id.clone()).await.unwrap();
    assert_eq!(after.unseen, None);
    // Seeing is not activity: the order of the list stays.
    assert_eq!(after.updated_at, before.updated_at);
    drop(core);
    let core = Core::initialize(dir.path().into()).unwrap();
    assert_eq!(unseen(core.database(), &id), None);
    assert_eq!(unseen(core.database(), &other), Some(RunResult::Completed));

    turn(core.database(), &id, MessageStatus::Failed);
    assert_eq!(unseen(core.database(), &id), Some(RunResult::Failed));
}

/// The write can come late, when the next message was sent already.
#[tokio::test]
async fn ca6_seeing_a_result_does_not_see_the_reply_being_written() {
    let dir = tempdir().unwrap();
    let core = Core::initialize(dir.path().into()).unwrap();
    let id = thread(core.database(), "a", MessageStatus::Completed);
    let reply = turn(core.database(), &id, MessageStatus::Streaming);

    core.mark_seen(id.clone()).await.unwrap();
    core.update_message(reply, "hello".into(), MessageStatus::Completed)
        .await
        .unwrap();

    assert_eq!(unseen(core.database(), &id), Some(RunResult::Completed));
}

#[tokio::test]
async fn ca6_a_thread_that_is_gone_cannot_be_seen() {
    let dir = tempdir().unwrap();
    let core = Core::initialize(dir.path().into()).unwrap();
    let missing = uuid::Uuid::new_v4().to_string();
    assert_eq!(core.mark_seen(missing).await.unwrap_err().kind, "not_found");
    let invalid = core.mark_seen("not an id".into()).await;
    assert_eq!(invalid.unwrap_err().kind, "validation");
}

/// Every row of every table, by column name, but the new columns.
fn rows(connection: &Connection) -> Vec<String> {
    let mut rows = Vec::new();
    for table in ["projects", "conversations", "messages", "external_sessions"] {
        let mut statement = connection
            .prepare(&format!("SELECT * FROM {table} ORDER BY id"))
            .unwrap();
        let names: Vec<String> = statement.column_names().iter().map(|n| n.to_string()).collect();
        let mut found = statement.query([]).unwrap();
        while let Some(row) = found.next().unwrap() {
            let mut line = format!("{table}:");
            for (index, name) in names.iter().enumerate() {
                let new = [
                    "seen_sequence",
                    "pinned_at",
                    "settled_at",
                    "permission_level",
                    "model_id",
                    "root_path",
                    "side_of",
                    "terminal_agent",
                    "terminal_end",
                ]
                .contains(&name.as_str());
                if !new && !name.starts_with("chosen_") {
                    let value: rusqlite::types::Value = row.get(index).unwrap();
                    line.push_str(&format!(" {name}={value:?}"));
                }
            }
            rows.push(line);
        }
    }
    rows
}

#[test]
fn ca7_a_version_5_database_keeps_everything_and_its_threads_count_as_seen() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("talo.db");
    let connection = Connection::open(&path).unwrap();
    for migration in VERSION_5 {
        connection.execute_batch(migration).unwrap();
    }
    connection.pragma_update(None, "user_version", 5).unwrap();
    let id = |n: u32| format!("00000000-0000-4000-8000-{n:012}");
    let (project, done, failed, empty) = (id(1), id(2), id(3), id(4));
    connection
        .execute_batch(&format!(
            "INSERT INTO projects VALUES ('{project}', 'Api', 'x', 'a', 'b');
             INSERT INTO conversations VALUES
               ('{done}', '{project}', 'Done', 'a', 'b', 'anthropic', 'opus', '/dev/api', 'main'),
               ('{failed}', NULL, 'Failed', 'a', 'c', NULL, NULL, NULL, NULL),
               ('{empty}', NULL, 'Empty', 'a', 'd', NULL, NULL, NULL, NULL);
             INSERT INTO external_sessions VALUES ('s', '{done}', 'claude', 'session-1', 'a');
             INSERT INTO messages VALUES
               ('{}', '{done}', 1, 'user', 'hi', 'completed', 'a', 'a'),
               ('{}', '{done}', 2, 'assistant', 'hello', 'completed', 'a', 'a'),
               ('{}', '{failed}', 1, 'user', 'hi', 'completed', 'a', 'a'),
               ('{}', '{failed}', 2, 'assistant', '', 'failed', 'a', 'a');",
            id(5),
            id(6),
            id(7),
            id(8),
        ))
        .unwrap();
    let before = rows(&connection);
    assert_eq!(before.len(), 9);
    drop(connection);

    // Opened twice: it migrates once.
    for _ in 0..2 {
        let db = Database::initialize(dir.path()).unwrap();
        for thread in [&done, &failed, &empty] {
            assert_eq!(unseen(&db, thread), None);
        }
        let connection = Connection::open(&path).unwrap();
        assert_eq!(rows(&connection), before);
        let version: u32 = connection
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .unwrap();
        assert_eq!(version, 14);
    }

    // Only what comes next is new.
    let db = Database::initialize(dir.path()).unwrap();
    turn(&db, &done, MessageStatus::Completed);
    turn(&db, &empty, MessageStatus::Failed);
    assert_eq!(unseen(&db, &done), Some(RunResult::Completed));
    assert_eq!(unseen(&db, &failed), None);
    assert_eq!(unseen(&db, &empty), Some(RunResult::Failed));
}

/// Talo's own database stops at version 5: the copy of it is migrated when it opens.
#[tokio::test]
async fn ca7_the_threads_copied_from_talo_count_as_seen_and_talos_file_stays_at_version_5() {
    use talo_core::data_dir::{FolderLock, copy_from_talo};
    let root = tempdir().unwrap();
    let (talo, own) = (root.path().join("talo"), root.path().join("own"));
    std::fs::create_dir(&talo).unwrap();
    let connection = Connection::open(talo.join("talo.db")).unwrap();
    for migration in VERSION_5 {
        connection.execute_batch(migration).unwrap();
    }
    connection.pragma_update(None, "user_version", 5).unwrap();
    connection
        .execute_batch(
            "INSERT INTO conversations (id, title, created_at, updated_at) VALUES ('t', 'T', 'a', 'a');
             INSERT INTO messages VALUES ('m', 't', 1, 'assistant', 'hi', 'completed', 'a', 'a');",
        )
        .unwrap();
    drop(connection);

    let lock = FolderLock::acquire(&own).unwrap().unwrap();
    assert!(copy_from_talo(&talo, &lock).unwrap());
    let core = Core::initialize(own).unwrap();

    let threads = core.list_conversations(None).await.unwrap();
    assert_eq!(threads.len(), 1);
    assert_eq!(threads[0].unseen, None);
    let version: u32 = Connection::open(talo.join("talo.db"))
        .unwrap()
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .unwrap();
    assert_eq!(version, 5);
}

/// Every version agent-deck could have left, with a reply cut by a crash, opened twice.
#[test]
fn ca7_every_older_version_opens_with_its_threads_seen() {
    for version in 1..=5 {
        let dir = tempdir().unwrap();
        old(dir.path(), version);
        for _ in 0..2 {
            let db = Database::initialize(dir.path()).unwrap();
            let threads = db.list_conversations(None).unwrap();
            assert_eq!(threads.len(), 3, "version {version}");
            assert!(threads.iter().all(|thread| thread.unseen.is_none()));
        }
    }
}

#[test]
fn a_migration_that_fails_halfway_leaves_version_5_as_it_was() {
    let dir = tempdir().unwrap();
    let connection = old(dir.path(), 5);
    connection
        .execute_batch(
            "CREATE TRIGGER fails BEFORE UPDATE ON conversations
             BEGIN SELECT RAISE(ABORT, 'no'); END;",
        )
        .unwrap();
    assert!(Database::initialize(dir.path()).is_err());
    let version: u32 = connection
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .unwrap();
    assert_eq!(version, 5);
    assert!(connection.prepare("SELECT seen_sequence FROM conversations").is_err());
}

/// A database of `version` with a thread per way a reply can be left.
fn old(dir: &std::path::Path, version: usize) -> Connection {
    let connection = Connection::open(dir.join("talo.db")).unwrap();
    for migration in &VERSION_5[..version] {
        connection.execute_batch(migration).unwrap();
    }
    connection
        .pragma_update(None, "user_version", version as u32)
        .unwrap();
    // The messages have an order of their own since version 3.
    let (column, value) = if version >= 3 { ("sequence, ", "1, ") } else { ("", "") };
    for status in ["completed", "failed", "streaming"] {
        connection
            .execute_batch(&format!(
                "INSERT INTO conversations (id, title, created_at, updated_at)
                 VALUES ('{status}', 'T', 'a', 'a');
                 INSERT INTO messages (id, conversation_id, {column}role, content, status,
                    created_at, updated_at)
                 VALUES ('m-{status}', '{status}', {value}'assistant', 'x', '{status}', 'a', 'a');"
            ))
            .unwrap();
    }
    connection
}
