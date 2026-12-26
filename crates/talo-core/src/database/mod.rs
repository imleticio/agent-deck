mod links;
mod projects;
mod scripts;
mod turns;

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use chrono::{DateTime, SecondsFormat, Utc};
use rusqlite::types::ValueRef;
use rusqlite::{
    Connection, Error as SqlError, ErrorCode, OptionalExtension, Row, Transaction,
    TransactionBehavior, params,
};
use uuid::Uuid;

use crate::agents::{AgentModelChoice, PermissionLevel};
use crate::errors::{AppError, AppResult};
use crate::models::{
    Conversation, Message, MessageRole, MessageStatus, NewConversation, Placement, Project,
    RunResult, TerminalEnd, TerminalThread,
};
use crate::terminal_agents;

pub use scripts::ProjectScript;
pub(crate) use turns::{StoredTurn, TurnChanges, TurnRow};

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExternalSession {
    pub conversation_id: String,
    pub external_id: String,
}

const MIGRATIONS: [&str; 14] = [
    include_str!("migrations/001_core.sql"),
    include_str!("migrations/002_external_sessions.sql"),
    include_str!("migrations/003_message_streaming_order.sql"),
    include_str!("migrations/004_conversation_model.sql"),
    include_str!("migrations/005_conversation_branch.sql"),
    include_str!("migrations/006_seen_results.sql"),
    include_str!("migrations/007_organized_threads.sql"),
    include_str!("migrations/008_saved_turns.sql"),
    include_str!("migrations/009_chosen_model.sql"),
    include_str!("migrations/010_permission_level.sql"),
    include_str!("migrations/011_reply_model.sql"),
    include_str!("migrations/012_project_folder.sql"),
    include_str!("migrations/013_side_panel.sql"),
    include_str!("migrations/014_terminal_agents.sql"),
];

/// Every conversation as [`conversation_row`] reads it: with its agent, and the status of its last
/// reply (`result`) if it is later than what was seen. A settled thread has none: it counts as seen.
const CONVERSATIONS: &str = "SELECT conversations.*, \
    (SELECT external_id FROM external_sessions WHERE conversation_id = conversations.id \
        AND provider = 'terminal') AS terminal_session, \
    (SELECT provider FROM external_sessions WHERE conversation_id = conversations.id \
        AND provider != 'terminal' ORDER BY created_at DESC, id DESC LIMIT 1) AS agent_id, \
    (SELECT status FROM messages WHERE conversation_id = conversations.id \
        AND role = 'assistant' AND sequence > seen_sequence AND settled_at IS NULL \
        ORDER BY sequence DESC LIMIT 1) AS result \
    FROM conversations";

/// The database file in the data directory.
pub(crate) const FILE: &str = "talo.db";

/// The newest `user_version` this application understands.
pub(crate) const SCHEMA_VERSION: u32 = MIGRATIONS.len() as u32;

/// The error for a database written by a newer application.
pub(crate) fn unsupported_schema(version: u32) -> AppError {
    AppError::new(
        "unsupported_schema",
        format!("Database schema version {version} is newer than this application"),
    )
}

#[derive(Clone)]
pub struct Database {
    path: PathBuf,
}

impl Database {
    pub fn external_session(
        &self,
        conversation_id: &str,
        provider: &str,
    ) -> AppResult<ExternalSession> {
        self.connect()?.query_row(
            "SELECT conversation_id, external_id FROM external_sessions WHERE conversation_id = ?1 AND provider = ?2",
            params![conversation_id, provider],
            |row| Ok(ExternalSession { conversation_id: row.get(0)?, external_id: row.get(1)? }),
        ).optional().map_err(sql_error)?.ok_or_else(|| not_found("External session"))
    }

    pub fn link_session(
        &self,
        conversation_id: &str,
        provider: &str,
        external_id: &str,
    ) -> AppResult<ExternalSession> {
        let mut connection = self.connect()?;
        let transaction = connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(sql_error)?;
        if transaction
            .query_row(
                "SELECT 1 FROM external_sessions WHERE conversation_id = ?1 AND provider = ?2",
                params![conversation_id, provider],
                |_| Ok(()),
            )
            .optional()
            .map_err(sql_error)?
            .is_some()
        {
            return Err(AppError::new(
                "constraint",
                "Thread already has an external session",
            ));
        }
        transaction.execute(
            "INSERT INTO external_sessions (id, conversation_id, provider, external_id, created_at) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![Uuid::new_v4().to_string(), conversation_id, provider, external_id, timestamp()],
        ).map_err(sql_error)?;
        transaction.commit().map_err(sql_error)?;
        Ok(ExternalSession {
            conversation_id: conversation_id.to_owned(),
            external_id: external_id.to_owned(),
        })
    }

    /// The data directory, where the database is.
    pub(crate) fn directory(&self) -> &Path {
        self.path.parent().unwrap_or(Path::new(""))
    }

    pub fn initialize(directory: &Path) -> AppResult<Self> {
        fs::create_dir_all(directory)
            .map_err(|error| AppError::new("storage", error.to_string()))?;
        let database = Self {
            path: directory.join(FILE),
        };
        let mut connection = database.connect()?;
        // Acquire the writer lock before inspecting the schema version so two startups
        // cannot both attempt to apply the same migration.
        let transaction = connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(sql_error)?;
        let version: u32 = transaction
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .map_err(sql_error)?;
        if version > SCHEMA_VERSION {
            return Err(unsupported_schema(version));
        }
        for (index, migration) in MIGRATIONS.iter().enumerate().skip(version as usize) {
            transaction.execute_batch(migration).map_err(sql_error)?;
            transaction
                .pragma_update(None, "user_version", (index + 1) as u32)
                .map_err(sql_error)?;
        }
        // Only change them after confirming the schema is supported and all migrations succeed. The
        // side conversations last what the app does.
        transaction
            .execute("DELETE FROM conversations WHERE side_of IS NOT NULL", [])
            .map_err(sql_error)?;
        turns::recover(&transaction).map_err(sql_error)?;
        transaction
            .execute(
                "UPDATE messages SET status = 'interrupted', updated_at = ?1 WHERE status = 'streaming'",
                [timestamp()],
            )
            .map_err(sql_error)?;
        transaction.commit().map_err(sql_error)?;
        Ok(database)
    }

    fn connect(&self) -> AppResult<Connection> {
        let connection = Connection::open(&self.path).map_err(sql_error)?;
        connection
            .busy_timeout(Duration::from_secs(5))
            .map_err(sql_error)?;
        connection
            .pragma_update(None, "foreign_keys", "ON")
            .map_err(sql_error)?;
        connection
            .pragma_update(None, "journal_mode", "WAL")
            .map_err(sql_error)?;
        // What is deleted is overwritten, not only forgotten: outputs may have secrets. In every
        // connection, since an update frees pages too. The last one to close empties the WAL.
        connection
            .pragma_update(None, "secure_delete", "ON")
            .map_err(sql_error)?;
        Ok(connection)
    }

    pub fn create_project(&self, name: &str, description: Option<&str>) -> AppResult<Project> {
        let now = timestamp();
        let project = Project {
            id: Uuid::new_v4().to_string(),
            name: name.to_owned(),
            description: description.map(str::to_owned),
            created_at: now.clone(),
            updated_at: now,
            root_path: None,
        };
        self.connect()?
            .execute(
                "INSERT INTO projects (id, name, description, created_at, updated_at) VALUES (?1, ?2, ?3, ?4, ?5)",
                params![
                    project.id,
                    project.name,
                    project.description,
                    project.created_at,
                    project.updated_at
                ],
            )
            .map_err(sql_error)?;
        Ok(project)
    }

    pub fn list_projects(&self) -> AppResult<Vec<Project>> {
        let connection = self.connect()?;
        let mut statement = connection
            .prepare("SELECT * FROM projects ORDER BY created_at, id")
            .map_err(sql_error)?;
        statement
            .query_map([], project_row)
            .map_err(sql_error)?
            .collect::<Result<_, _>>()
            .map_err(sql_error)
    }

    pub fn get_project(&self, id: &str) -> AppResult<Project> {
        self.connect()?
            .query_row("SELECT * FROM projects WHERE id = ?1", [id], project_row)
            .optional()
            .map_err(sql_error)?
            .ok_or_else(|| not_found("Project"))
    }

    pub fn update_project(
        &self,
        id: &str,
        name: &str,
        description: Option<&str>,
    ) -> AppResult<Project> {
        let connection = self.connect()?;
        let changed = connection
            .execute(
                "UPDATE projects SET name = ?2, description = ?3, updated_at = ?4 WHERE id = ?1",
                params![id, name, description, timestamp()],
            )
            .map_err(sql_error)?;
        if changed == 0 {
            return Err(not_found("Project"));
        }
        self.get_project(id)
    }

    pub fn delete_project(&self, id: &str) -> AppResult<()> {
        let changed = self
            .connect()?
            .execute("DELETE FROM projects WHERE id = ?1", [id])
            .map_err(sql_error)?;
        if changed == 0 {
            return Err(not_found("Project"));
        }
        Ok(())
    }

    pub fn create_conversation(
        &self,
        project_id: Option<&str>,
        title: &str,
    ) -> AppResult<Conversation> {
        self.create_conversation_with_repository(project_id, title, None, None)
    }

    pub fn create_conversation_with_repository(
        &self,
        project_id: Option<&str>,
        title: &str,
        repository_path: Option<&str>,
        branch: Option<&str>,
    ) -> AppResult<Conversation> {
        let new = NewConversation {
            project_id: project_id.map(str::to_owned),
            title: title.to_owned(),
            repository_path: repository_path.map(str::to_owned),
            ..NewConversation::default()
        };
        self.insert_conversation(new, branch)
    }

    pub fn insert_conversation(
        &self,
        new: NewConversation,
        branch: Option<&str>,
    ) -> AppResult<Conversation> {
        let now = timestamp();
        let conversation = Conversation {
            id: Uuid::new_v4().to_string(),
            project_id: new.project_id,
            title: new.title,
            created_at: now.clone(),
            updated_at: now,
            last_provider_id: None,
            last_model_id: None,
            repository_path: new.repository_path,
            branch: branch.map(str::to_owned),
            agent_id: None,
            unseen: None,
            pinned_at: None,
            settled_at: None,
            model: new.model,
            permission: new.permission,
            terminal: new.terminal,
        };
        let model = conversation.model.as_ref();
        let mut connection = self.connect()?;
        let transaction = connection.transaction().map_err(sql_error)?;
        transaction
            .execute(
                "INSERT INTO conversations (id, project_id, title, created_at, updated_at, repository_path, branch, chosen_provider_id, chosen_model_id, chosen_effort, permission_level, terminal_agent) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
                params![
                    conversation.id,
                    conversation.project_id,
                    conversation.title,
                    conversation.created_at,
                    conversation.updated_at,
                    conversation.repository_path,
                    conversation.branch,
                    model.map(|model| &model.provider_id),
                    model.map(|model| &model.model_id),
                    model.and_then(|model| model.variant.as_ref()),
                    conversation.permission.key(),
                    conversation.terminal.as_ref().map(|terminal| &terminal.agent),
                ],
            )
            .map_err(sql_error)?;
        if let Some(terminal) = &conversation.terminal {
            put_terminal_session(&transaction, &conversation.id, terminal.session.as_deref())?;
        }
        transaction.commit().map_err(sql_error)?;
        Ok(conversation)
    }

    /// The agent of a terminal thread runs again, in `session`: the thread is active, and not settled.
    pub fn begin_terminal(&self, id: &str, session: Option<&str>) -> AppResult<Conversation> {
        let mut connection = self.connect()?;
        let transaction = connection.transaction().map_err(sql_error)?;
        let changed = transaction
            .execute(
                "UPDATE conversations SET terminal_end = NULL, settled_at = NULL, updated_at = ?2 \
                 WHERE id = ?1 AND terminal_agent IS NOT NULL",
                params![id, timestamp()],
            )
            .map_err(sql_error)?;
        if changed == 0 {
            return Err(not_found("Thread"));
        }
        put_terminal_session(&transaction, id, session)?;
        transaction.commit().map_err(sql_error)?;
        self.get_conversation(id)
    }

    /// The agent of a terminal thread ended.
    pub fn end_terminal(&self, id: &str, end: TerminalEnd) -> AppResult<()> {
        let code = match end {
            TerminalEnd::Code(code) => i64::from(code),
            TerminalEnd::Stopped => -1,
        };
        let changed = self
            .connect()?
            .execute(
                "UPDATE conversations SET terminal_end = ?2, updated_at = ?3 \
                 WHERE id = ?1 AND terminal_agent IS NOT NULL",
                params![id, code, timestamp()],
            )
            .map_err(sql_error)?;
        if changed == 0 {
            return Err(not_found("Thread"));
        }
        Ok(())
    }

    /// A conversation beside `thread`, in its folder and with its chosen model, that asks before
    /// everything. No list has it.
    pub fn insert_side_conversation(&self, thread: &str) -> AppResult<Conversation> {
        let id = Uuid::new_v4().to_string();
        let changed = self
            .connect()?
            .execute(
                "INSERT INTO conversations (id, project_id, title, created_at, updated_at, \
                    repository_path, branch, chosen_provider_id, chosen_model_id, chosen_effort, \
                    permission_level, side_of) \
                 SELECT ?1, project_id, title, ?2, ?2, repository_path, branch, chosen_provider_id, \
                    chosen_model_id, chosen_effort, ?3, id \
                 FROM conversations WHERE id = ?4 AND side_of IS NULL",
                params![id, timestamp(), PermissionLevel::AskFirst.key(), thread],
            )
            .map_err(sql_error)?;
        if changed == 0 {
            return Err(not_found("Thread"));
        }
        self.get_conversation(&id)
    }

    /// The thread that a side conversation is beside of; `None`: it is a thread.
    pub fn side_of(&self, id: &str) -> AppResult<Option<String>> {
        self.connect()?
            .query_row("SELECT side_of FROM conversations WHERE id = ?1", [id], |row| row.get(0))
            .optional()
            .map_err(sql_error)?
            .ok_or_else(|| not_found("Thread"))
    }

    /// The side conversations of `thread`.
    pub fn sides_of(&self, thread: &str) -> AppResult<Vec<String>> {
        let connection = self.connect()?;
        let mut statement = connection
            .prepare("SELECT id FROM conversations WHERE side_of = ?1")
            .map_err(sql_error)?;
        statement
            .query_map([thread], |row| row.get(0))
            .map_err(sql_error)?
            .collect::<Result<_, _>>()
            .map_err(sql_error)
    }

    /// The threads, without the conversations beside them.
    pub fn list_conversations(&self, project_id: Option<&str>) -> AppResult<Vec<Conversation>> {
        let connection = self.connect()?;
        let mut statement = connection
            .prepare(&format!(
                "{CONVERSATIONS} WHERE side_of IS NULL AND (?1 IS NULL OR project_id = ?1) \
                 ORDER BY created_at, id"
            ))
            .map_err(sql_error)?;
        statement
            .query_map([project_id], conversation_row)
            .map_err(sql_error)?
            .collect::<Result<_, _>>()
            .map_err(sql_error)
    }

    pub fn get_conversation(&self, id: &str) -> AppResult<Conversation> {
        self.connect()?
            .query_row(
                &format!("{CONVERSATIONS} WHERE id = ?1"),
                [id],
                conversation_row,
            )
            .optional()
            .map_err(sql_error)?
            .ok_or_else(|| not_found("Thread"))
    }

    /// It is not activity: `updated_at` stays.
    pub fn rename_conversation(&self, id: &str, title: &str) -> AppResult<Conversation> {
        let changed = self
            .connect()?
            .execute(
                "UPDATE conversations SET title = ?2 WHERE id = ?1",
                params![id, title],
            )
            .map_err(sql_error)?;
        if changed == 0 {
            return Err(not_found("Thread"));
        }
        self.get_conversation(id)
    }

    /// It is not activity: `updated_at` stays.
    pub fn choose_model(&self, id: &str, model: Option<&AgentModelChoice>) -> AppResult<()> {
        let changed = self
            .connect()?
            .execute(
                "UPDATE conversations SET chosen_provider_id = ?2, chosen_model_id = ?3, \
                    chosen_effort = ?4 WHERE id = ?1",
                params![
                    id,
                    model.map(|model| &model.provider_id),
                    model.map(|model| &model.model_id),
                    model.and_then(|model| model.variant.as_ref()),
                ],
            )
            .map_err(sql_error)?;
        if changed == 0 {
            return Err(not_found("Thread"));
        }
        Ok(())
    }

    /// It is not activity: `updated_at` stays.
    pub fn choose_permission(&self, id: &str, level: PermissionLevel) -> AppResult<()> {
        let changed = self
            .connect()?
            .execute(
                "UPDATE conversations SET permission_level = ?2 WHERE id = ?1",
                params![id, level.key()],
            )
            .map_err(sql_error)?;
        if changed == 0 {
            return Err(not_found("Thread"));
        }
        Ok(())
    }

    /// The one that answered last, and that writes its reply `message_id`.
    pub fn set_answering_model(
        &self,
        id: &str,
        message_id: &str,
        model: Option<&(String, String)>,
    ) -> AppResult<()> {
        let mut connection = self.connect()?;
        let transaction = connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(sql_error)?;
        let changed = transaction
            .execute(
                "UPDATE conversations SET last_provider_id = ?2, last_model_id = ?3 WHERE id = ?1",
                params![id, model.map(|model| &model.0), model.map(|model| &model.1)],
            )
            .map_err(sql_error)?;
        if changed == 0 {
            return Err(not_found("Thread"));
        }
        if let Some((_, model)) = model {
            transaction
                .execute(
                    "UPDATE messages SET model_id = ?2 WHERE id = ?1",
                    params![message_id, model],
                )
                .map_err(sql_error)?;
        }
        transaction.commit().map_err(sql_error)
    }

    /// The results the conversation has now were seen; not the reply being written, if there is one.
    pub fn mark_seen(&self, id: &str) -> AppResult<()> {
        let changed = self
            .connect()?
            .execute(
                "UPDATE conversations SET seen_sequence = MAX(seen_sequence, COALESCE( \
                    (SELECT MAX(sequence) FROM messages \
                        WHERE conversation_id = ?1 AND status != 'streaming'), 0)) \
                 WHERE id = ?1",
                [id],
            )
            .map_err(sql_error)?;
        if changed == 0 {
            return Err(not_found("Thread"));
        }
        Ok(())
    }

    /// Pins, settles or puts back the conversation. A settled one is not pinned.
    pub fn place_conversation(&self, id: &str, placement: &Placement) -> AppResult<()> {
        let settled = placement.settled_at.map(stored);
        let pinned = placement.pinned_at.map(stored).filter(|_| settled.is_none());
        let changed = self
            .connect()?
            .execute(
                "UPDATE conversations SET pinned_at = ?2, settled_at = ?3, \
                    seen_sequence = MAX(seen_sequence, COALESCE( \
                        (SELECT MAX(sequence) FROM messages WHERE conversation_id = ?1 \
                            AND status != 'streaming' AND created_at <= ?4), 0)) \
                 WHERE id = ?1",
                params![id, pinned, settled, placement.seen_until.map(stored)],
            )
            .map_err(sql_error)?;
        if changed == 0 {
            return Err(not_found("Thread"));
        }
        Ok(())
    }

    pub fn delete_conversation(&self, id: &str) -> AppResult<()> {
        let changed = self
            .connect()?
            .execute("DELETE FROM conversations WHERE id = ?1", [id])
            .map_err(sql_error)?;
        if changed == 0 {
            return Err(not_found("Thread"));
        }
        Ok(())
    }

    pub fn create_message(
        &self,
        conversation_id: &str,
        role: MessageRole,
        content: &str,
        status: MessageStatus,
    ) -> AppResult<Message> {
        let now = timestamp();
        let message = Message {
            id: Uuid::new_v4().to_string(),
            conversation_id: conversation_id.to_owned(),
            sequence: 0,
            role,
            content: content.to_owned(),
            status,
            model_id: None,
            created_at: now.clone(),
            updated_at: now.clone(),
        };
        let mut connection = self.connect()?;
        let transaction = connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(sql_error)?;
        let sequence: i64 = transaction
            .query_row(
                "SELECT COALESCE(MAX(sequence), 0) + 1 FROM messages WHERE conversation_id = ?1",
                [conversation_id],
                |row| row.get(0),
            )
            .map_err(sql_error)?;
        transaction
            .execute(
                "INSERT INTO messages (id, conversation_id, sequence, role, content, status, created_at, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    message.id,
                    message.conversation_id,
                    sequence,
                    role.as_str(),
                    message.content,
                    status.as_str(),
                    now,
                    now
                ],
            )
            .map_err(sql_error)?;
        transaction
            .execute(
                "UPDATE conversations SET updated_at = ?2 WHERE id = ?1",
                params![conversation_id, now],
            )
            .map_err(sql_error)?;
        if matches!(role, MessageRole::User) {
            // Writing in a settled thread puts it back. What it had before was seen.
            transaction
                .execute(
                    "UPDATE conversations SET settled_at = NULL, seen_sequence = ?2 \
                     WHERE id = ?1 AND settled_at IS NOT NULL",
                    params![conversation_id, sequence],
                )
                .map_err(sql_error)?;
        }
        transaction.commit().map_err(sql_error)?;
        Ok(Message {
            sequence,
            ..message
        })
    }

    pub fn list_messages(&self, conversation_id: &str) -> AppResult<Vec<Message>> {
        let connection = self.connect()?;
        // Distinguish an empty conversation from a missing one.
        connection
            .query_row(
                "SELECT 1 FROM conversations WHERE id = ?1",
                [conversation_id],
                |_| Ok(()),
            )
            .optional()
            .map_err(sql_error)?
            .ok_or_else(|| not_found("Thread"))?;
        let mut statement = connection
            .prepare("SELECT * FROM messages WHERE conversation_id = ?1 ORDER BY sequence")
            .map_err(sql_error)?;
        statement
            .query_map([conversation_id], message_row)
            .map_err(sql_error)?
            .collect::<Result<_, _>>()
            .map_err(sql_error)
    }

    pub fn update_message(
        &self,
        id: &str,
        content: &str,
        status: MessageStatus,
        validate_transition: impl FnOnce(MessageStatus, MessageStatus) -> AppResult<()>,
    ) -> AppResult<Message> {
        let mut connection = self.connect()?;
        let transaction = connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(sql_error)?;
        let message = change_message(&transaction, id, Some(content), status, validate_transition)?;
        transaction.commit().map_err(sql_error)?;
        Ok(message)
    }
}

/// Gives a message its next status, and `content` if there is another one.
fn change_message(
    transaction: &Transaction<'_>,
    id: &str,
    content: Option<&str>,
    status: MessageStatus,
    validate_transition: impl FnOnce(MessageStatus, MessageStatus) -> AppResult<()>,
) -> AppResult<Message> {
    let previous = transaction
        .query_row("SELECT * FROM messages WHERE id = ?1", [id], message_row)
        .optional()
        .map_err(sql_error)?
        .ok_or_else(|| not_found("Message"))?;
    validate_transition(previous.status, status)?;
    let now = timestamp();
    let content = content.unwrap_or(&previous.content);
    transaction
        .execute(
            "UPDATE messages SET content = ?2, status = ?3, updated_at = ?4 WHERE id = ?1",
            params![id, content, status.as_str(), now],
        )
        .map_err(sql_error)?;
    let message = transaction
        .query_row("SELECT * FROM messages WHERE id = ?1", [id], message_row)
        .map_err(sql_error)?;
    transaction
        .execute(
            "UPDATE conversations SET updated_at = ?2 WHERE id = ?1",
            params![message.conversation_id, now],
        )
        .map_err(sql_error)?;
    Ok(message)
}

fn timestamp() -> String {
    stored(SystemTime::now())
}

/// A time as it is stored: two of them have the order of their texts.
fn stored(time: SystemTime) -> String {
    DateTime::<Utc>::from(time).to_rfc3339_opts(SecondsFormat::Micros, true)
}

fn not_found(entity: &str) -> AppError {
    AppError::new("not_found", format!("{entity} not found"))
}

fn sql_error(error: SqlError) -> AppError {
    match &error {
        SqlError::SqliteFailure(failure, _) if failure.code == ErrorCode::ConstraintViolation => {
            AppError::new(
                "constraint",
                "Database relationship or value constraint failed",
            )
        }
        _ => AppError::new("storage", error.to_string()),
    }
}

fn project_row(row: &Row<'_>) -> rusqlite::Result<Project> {
    Ok(Project {
        id: row.get(0)?,
        name: row.get(1)?,
        description: row.get(2)?,
        created_at: row.get(3)?,
        updated_at: row.get(4)?,
        root_path: row.get("root_path")?,
    })
}

/// The only session that the agent of a terminal thread can go on with.
fn put_terminal_session(connection: &Connection, id: &str, session: Option<&str>) -> AppResult<()> {
    connection
        .execute(
            "DELETE FROM external_sessions WHERE conversation_id = ?1 AND provider = ?2",
            params![id, terminal_agents::PROVIDER],
        )
        .map_err(sql_error)?;
    if let Some(session) = session {
        connection
            .execute(
                "INSERT INTO external_sessions (id, conversation_id, provider, external_id, created_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![Uuid::new_v4().to_string(), id, terminal_agents::PROVIDER, session, timestamp()],
            )
            .map_err(sql_error)?;
    }
    Ok(())
}

fn terminal_of(row: &Row<'_>) -> rusqlite::Result<Option<TerminalThread>> {
    let Some(agent) = row.get("terminal_agent")? else {
        return Ok(None);
    };
    let end = row.get::<_, Option<i64>>("terminal_end")?;
    Ok(Some(TerminalThread {
        agent,
        end: end.map(|code| u32::try_from(code).map_or(TerminalEnd::Stopped, TerminalEnd::Code)),
        session: row.get("terminal_session")?,
    }))
}

fn conversation_row(row: &Row<'_>) -> rusqlite::Result<Conversation> {
    let provider: Option<String> = row.get("chosen_provider_id")?;
    let model: Option<String> = row.get("chosen_model_id")?;
    let variant = row.get("chosen_effort")?;
    Ok(Conversation {
        id: row.get(0)?,
        project_id: row.get(1)?,
        title: row.get(2)?,
        created_at: row.get(3)?,
        updated_at: row.get(4)?,
        last_provider_id: row.get(5)?,
        last_model_id: row.get(6)?,
        repository_path: row.get(7)?,
        branch: row.get(8)?,
        agent_id: row.get("agent_id")?,
        unseen: match row.get::<_, Option<String>>("result")?.as_deref() {
            Some("completed") => Some(RunResult::Completed),
            Some("failed") => Some(RunResult::Failed),
            _ => None,
        },
        // After `seen_sequence` (9), which only `result` needs.
        pinned_at: row.get(10)?,
        settled_at: row.get(11)?,
        model: provider
            .zip(model)
            .map(|(provider_id, model_id)| AgentModelChoice {
                provider_id,
                model_id,
                variant,
            }),
        permission: match row.get_ref("permission_level")? {
            ValueRef::Null => PermissionLevel::AcceptEdits,
            // Also one that is not text.
            level => PermissionLevel::from_key(level.as_str().unwrap_or_default()),
        },
        terminal: terminal_of(row)?,
    })
}

fn message_row(row: &Row<'_>) -> rusqlite::Result<Message> {
    let role: String = row.get(3)?;
    let status: String = row.get(5)?;
    let invalid = |column| {
        SqlError::InvalidColumnType(column, "invalid enum".into(), rusqlite::types::Type::Text)
    };
    let role = match role.as_str() {
        "system" => MessageRole::System,
        "user" => MessageRole::User,
        "assistant" => MessageRole::Assistant,
        "tool" => MessageRole::Tool,
        _ => return Err(invalid(3)),
    };
    let status = match status.as_str() {
        "completed" => MessageStatus::Completed,
        "streaming" => MessageStatus::Streaming,
        "failed" => MessageStatus::Failed,
        "interrupted" => MessageStatus::Interrupted,
        _ => return Err(invalid(5)),
    };
    Ok(Message {
        id: row.get(0)?,
        conversation_id: row.get(1)?,
        sequence: row.get(2)?,
        role,
        content: row.get(4)?,
        status,
        model_id: row.get("model_id")?,
        created_at: row.get(6)?,
        updated_at: row.get(7)?,
    })
}
