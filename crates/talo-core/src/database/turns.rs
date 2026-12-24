//! The turns of the threads as they are stored (HU #32). What their JSON says is up to
//! `services/saved_turns.rs`.

use std::collections::HashSet;
use std::time::Duration;

use chrono::DateTime;
use rusqlite::types::ValueRef;
use rusqlite::{Row, Transaction, TransactionBehavior, params};

use super::{Database, change_message, sql_error, stored, timestamp};
use crate::errors::AppResult;
use crate::models::{Message, MessageStatus};

/// An item or a request of a turn.
#[derive(Debug, Clone)]
pub(crate) struct TurnRow {
    pub position: usize,
    pub kind: String,
    /// Of an action.
    pub state: Option<String>,
    pub version: i64,
    /// JSON.
    pub content: String,
}

/// What changed in a turn since it was last saved.
#[derive(Debug, Clone)]
pub(crate) struct TurnChanges {
    pub conversation_id: String,
    pub message_id: String,
    pub started_at: std::time::SystemTime,
    /// `None` while it runs.
    pub took: Option<Duration>,
    pub items: Vec<TurnRow>,
    /// All that wait now, if they changed.
    pub requests: Option<Vec<TurnRow>>,
}

/// A turn as it was saved.
#[derive(Debug, Clone)]
pub(crate) struct StoredTurn {
    pub message_id: String,
    pub took: Option<Duration>,
    pub items: Vec<TurnRow>,
    pub requests: Vec<TurnRow>,
}

impl Database {
    /// Saves all the `changes` or none; none if the turn ended. An error if the thread is not there
    /// any more.
    pub(crate) fn save_turn(&self, changes: &TurnChanges) -> AppResult<()> {
        let mut connection = self.connect()?;
        let transaction = connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(sql_error)?;
        write_turn(&transaction, changes)?;
        transaction.commit().map_err(sql_error)
    }

    /// Ends a turn: its reply gets its last status, and `content` if there is another one, with the
    /// last `changes`. Together, so the database is waited for once. If only the changes cannot be
    /// saved the reply is, and the second result says why.
    pub(crate) fn end_turn(
        &self,
        content: Option<&str>,
        status: MessageStatus,
        validate_transition: impl Fn(MessageStatus, MessageStatus) -> AppResult<()>,
        changes: &TurnChanges,
    ) -> AppResult<(Message, AppResult<()>)> {
        let mut connection = self.connect()?;
        let mut end = |with_changes: bool| {
            let transaction = connection
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(sql_error)?;
            let id = &changes.message_id;
            let message = change_message(&transaction, id, content, status, &validate_transition)?;
            let saved = if with_changes {
                write_turn(&transaction, changes)
            } else {
                Ok(())
            };
            // Without them, what was written until here goes too.
            let saved = saved.and_then(|()| transaction.commit().map_err(sql_error));
            Ok((message, saved))
        };
        let (message, saved) = end(true)?;
        if saved.is_ok() {
            return Ok((message, saved));
        }
        let (message, alone) = end(false)?;
        alone?;
        Ok((message, saved))
    }

    /// The turns saved of a conversation, oldest first, without those of the messages in `known`.
    pub(crate) fn turns(
        &self,
        conversation_id: &str,
        known: &HashSet<String>,
    ) -> AppResult<Vec<StoredTurn>> {
        let mut connection = self.connect()?;
        // One view of them: the thread may be deleted meanwhile.
        let transaction = connection.transaction().map_err(sql_error)?;
        let found = {
            let mut statement = transaction
                .prepare(
                    "SELECT turns.message_id, started_at, ended_at FROM turns \
                     JOIN messages ON messages.id = turns.message_id \
                     WHERE turns.conversation_id = ?1 ORDER BY sequence",
                )
                .map_err(sql_error)?;
            statement
                .query_map([conversation_id], |row| {
                    let took = text(row, 1)?.zip(text(row, 2)?);
                    Ok((
                        row.get::<_, String>(0)?,
                        took.and_then(|(started, ended)| between(&started, &ended)),
                    ))
                })
                .map_err(sql_error)?
                .collect::<Result<Vec<_>, _>>()
                .map_err(sql_error)?
        };
        found
            .into_iter()
            .filter(|(id, _)| !known.contains(id))
            .map(|(message_id, took)| {
                Ok(StoredTurn {
                    items: rows(
                        &transaction,
                        "SELECT position, kind, state, version, content FROM turn_items \
                         WHERE message_id = ?1 ORDER BY position",
                        &message_id,
                    )?,
                    requests: rows(
                        &transaction,
                        "SELECT position, kind, NULL, version, content FROM turn_requests \
                         WHERE message_id = ?1 ORDER BY position",
                        &message_id,
                    )?,
                    message_id,
                    took,
                })
            })
            .collect()
    }
}

fn write_turn(transaction: &Transaction<'_>, changes: &TurnChanges) -> AppResult<()> {
    let id = &changes.message_id;
    let ended_at = changes.took.map(|took| stored(changes.started_at + took));
    let written = transaction
        .execute(
            "INSERT INTO turns (message_id, conversation_id, started_at, updated_at, ended_at) \
             VALUES (?1, ?2, ?3, ?4, ?5) ON CONFLICT (message_id) DO UPDATE \
             SET updated_at = excluded.updated_at, ended_at = excluded.ended_at \
             WHERE turns.ended_at IS NULL",
            params![
                id,
                changes.conversation_id,
                stored(changes.started_at),
                timestamp(),
                ended_at
            ],
        )
        .map_err(sql_error)?;
    // It ended while these changes waited: its end had them.
    if written == 0 {
        return Ok(());
    }
    for item in &changes.items {
        transaction
            .execute(
                "INSERT OR REPLACE INTO turn_items \
                 (message_id, position, kind, state, version, content) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    id,
                    item.position,
                    item.kind,
                    item.state,
                    item.version,
                    item.content
                ],
            )
            .map_err(sql_error)?;
    }
    if let Some(requests) = &changes.requests {
        transaction
            .execute("DELETE FROM turn_requests WHERE message_id = ?1", [id])
            .map_err(sql_error)?;
        for request in requests {
            transaction
                .execute(
                    "INSERT INTO turn_requests (message_id, position, kind, version, content) \
                     VALUES (?1, ?2, ?3, ?4, ?5)",
                    params![
                        id,
                        request.position,
                        request.kind,
                        request.version,
                        request.content
                    ],
                )
                .map_err(sql_error)?;
        }
    }
    Ok(())
}

/// Ends the turns that were running when the app died, at the last time that something was saved of
/// them. Before their messages change: they say when that was.
pub(super) fn recover(transaction: &Transaction<'_>) -> rusqlite::Result<()> {
    transaction.execute_batch(
        "UPDATE turn_items SET state = 'interrupted' \
            WHERE state NOT IN ('completed', 'error', 'declined') \
            AND message_id IN (SELECT message_id FROM turns WHERE ended_at IS NULL);
         UPDATE turns SET ended_at = MAX(updated_at, \
                (SELECT updated_at FROM messages WHERE id = turns.message_id)) \
            WHERE ended_at IS NULL;",
    )
}

/// The rows of a turn in order. One with a value that cannot be read keeps what can be and has
/// version 0, which no format has.
fn rows(transaction: &Transaction<'_>, query: &str, message_id: &str) -> AppResult<Vec<TurnRow>> {
    let read = |row: &Row<'_>| {
        let position = number(row, 0)?.and_then(|position| usize::try_from(position).ok());
        let (kind, state) = (text(row, 1)?, text(row, 2)?);
        let state_is_read = state.is_some() || row.get_ref(2)? == ValueRef::Null;
        let (version, content) = (number(row, 3)?, text(row, 4)?);
        Ok(match (position, kind, version, content) {
            (Some(position), Some(kind), Some(version), Some(content)) if state_is_read => {
                TurnRow {
                    position,
                    kind,
                    state,
                    version,
                    content,
                }
            }
            (position, kind, ..) => TurnRow {
                position: position.unwrap_or_default(),
                kind: kind.unwrap_or_else(|| "unknown".into()),
                state,
                version: 0,
                content: String::new(),
            },
        })
    };
    transaction
        .prepare(query)
        .and_then(|mut statement| statement.query_map([message_id], read)?.collect())
        .map_err(sql_error)
}

/// The text in a column; `None` if there is anything else.
fn text(row: &Row<'_>, column: usize) -> rusqlite::Result<Option<String>> {
    Ok(row.get_ref(column)?.as_str().ok().map(str::to_owned))
}

/// The same with a whole number.
fn number(row: &Row<'_>, column: usize) -> rusqlite::Result<Option<i64>> {
    Ok(row.get_ref(column)?.as_i64().ok())
}

/// The time from one stored time to another; `None` if one cannot be read or they are backwards.
fn between(started: &str, ended: &str) -> Option<Duration> {
    let time = |text| DateTime::parse_from_rfc3339(text).ok();
    (time(ended)? - time(started)?).to_std().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The service writes nothing of a deleted thread. If it did, late, nothing would come back.
    #[test]
    fn hu32_ca7_a_late_write_does_not_bring_back_a_deleted_thread() {
        let dir = tempfile::tempdir().unwrap();
        let db = Database::initialize(dir.path()).unwrap();
        let thread = db.create_conversation(None, "Thread").unwrap();
        let role = crate::models::MessageRole::Assistant;
        let status = crate::models::MessageStatus::Streaming;
        let reply = db.create_message(&thread.id, role, "", status).unwrap();
        let mut changes = TurnChanges {
            conversation_id: thread.id.clone(),
            message_id: reply.id,
            started_at: std::time::SystemTime::now(),
            took: None,
            items: vec![TurnRow {
                position: 0,
                kind: "tool".into(),
                state: Some("running".into()),
                version: 1,
                content: "{}".into(),
            }],
            requests: None,
        };
        db.save_turn(&changes).unwrap();
        db.delete_conversation(&thread.id).unwrap();

        changes.took = Some(Duration::from_secs(1));
        assert_eq!(db.save_turn(&changes).unwrap_err().kind, "constraint");

        let rows: i64 = db
            .connect()
            .unwrap()
            .query_row(
                "SELECT (SELECT COUNT(*) FROM turns) + (SELECT COUNT(*) FROM turn_items)",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(rows, 0);
    }

    /// A save that was waiting when the turn ended comes after it.
    #[test]
    fn hu32_a_late_save_changes_nothing_of_a_turn_that_ended() {
        let dir = tempfile::tempdir().unwrap();
        let db = Database::initialize(dir.path()).unwrap();
        let thread = db.create_conversation(None, "Thread").unwrap();
        let role = crate::models::MessageRole::Assistant;
        let reply = db.create_message(&thread.id, role, "", MessageStatus::Streaming).unwrap();
        let changes = |state: &str, took| TurnChanges {
            conversation_id: thread.id.clone(),
            message_id: reply.id.clone(),
            started_at: std::time::SystemTime::now(),
            took,
            items: vec![TurnRow {
                position: 0,
                kind: "tool".into(),
                state: Some(state.into()),
                version: 1,
                content: "{}".into(),
            }],
            requests: None,
        };
        let took = Some(Duration::from_secs(3));
        let end = changes("completed", took);
        let (message, saved) =
            db.end_turn(Some("Done"), MessageStatus::Completed, |_, _| Ok(()), &end).unwrap();
        saved.unwrap();
        assert_eq!((&*message.content, message.status), ("Done", MessageStatus::Completed));

        db.save_turn(&changes("running", None)).unwrap();

        let turn = db.turns(&thread.id, &HashSet::new()).unwrap().remove(0);
        assert_eq!(turn.took, took);
        assert_eq!(turn.items[0].state.as_deref(), Some("completed"));
    }
}
