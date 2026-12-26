use std::time::SystemTime;

use serde::{Deserialize, Serialize};

use crate::agents::{AgentModelChoice, PermissionLevel};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Project {
    pub id: String,
    pub name: String,
    pub description: Option<String>,
    pub created_at: String,
    pub updated_at: String,
    /// The root of its repository's main checkout; `None`: one from before projects had a folder.
    pub root_path: Option<String>,
}

/// What came of giving a folder to a project ([`Core::add_project`](crate::Core::add_project)).
#[derive(Debug, Clone)]
pub enum ProjectFolder {
    Added(Project),
    /// It was already the folder of this one, and nothing changed.
    Existing(Project),
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Conversation {
    pub id: String,
    pub project_id: Option<String>,
    pub title: String,
    pub created_at: String,
    pub updated_at: String,
    pub last_provider_id: Option<String>,
    pub last_model_id: Option<String>,
    pub repository_path: Option<String>,
    pub branch: Option<String>,
    pub agent_id: Option<String>,
    /// How its last reply ended, until it is seen ([`Core::mark_seen`](crate::Core::mark_seen)).
    pub unseen: Option<RunResult>,
    /// Since when it is pinned.
    pub pinned_at: Option<String>,
    /// Since when it is settled: put away as done, until a message is sent in it.
    pub settled_at: Option<String>,
    /// The model its messages go to ([`Core::choose_model`](crate::Core::choose_model)); `None`: the
    /// agent's own.
    pub model: Option<AgentModelChoice>,
    /// What its agent may do without asking
    /// ([`Core::choose_permission`](crate::Core::choose_permission)).
    pub permission: PermissionLevel,
    /// The agent that runs in a terminal in its place (HU #4); `None`: it is a chat.
    pub terminal: Option<TerminalThread>,
}

/// What a thread is that shows the terminal of an agent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TerminalThread {
    /// The [`TerminalAgent`](crate::terminal_agents::TerminalAgent) it is of.
    pub agent: String,
    /// `None`: it runs, or it stopped with the app.
    pub end: Option<TerminalEnd>,
    /// The session of the agent, to go on with it.
    pub session: Option<String>,
}

/// How the process of a terminal agent ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum TerminalEnd {
    /// By itself, with this code.
    Code(u32),
    /// The user stopped it.
    Stopped,
}

/// What a new conversation has ([`Core::create`](crate::Core::create)).
#[derive(Debug, Clone, Default)]
pub struct NewConversation {
    pub project_id: Option<String>,
    pub title: String,
    pub repository_path: Option<String>,
    pub model: Option<AgentModelChoice>,
    pub permission: PermissionLevel,
    /// Its agent runs in a terminal.
    pub terminal: Option<TerminalThread>,
}

/// Where the user puts a thread in the list ([`Core::place_conversation`](crate::Core::place_conversation)).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Placement {
    pub pinned_at: Option<SystemTime>,
    /// Settling takes the pin away, and hides its result while it lasts.
    pub settled_at: Option<SystemTime>,
    /// Its results up to then were seen.
    pub seen_until: Option<SystemTime>,
}

/// How a reply that nobody interrupted ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum RunResult {
    Completed,
    Failed,
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum MessageRole {
    System,
    User,
    Assistant,
    Tool,
}

impl MessageRole {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::User => "user",
            Self::Assistant => "assistant",
            Self::Tool => "tool",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum MessageStatus {
    Completed,
    Streaming,
    Failed,
    Interrupted,
}

impl MessageStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Completed => "completed",
            Self::Streaming => "streaming",
            Self::Failed => "failed",
            Self::Interrupted => "interrupted",
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Message {
    pub id: String,
    pub conversation_id: String,
    pub sequence: i64,
    pub role: MessageRole,
    pub content: String,
    pub status: MessageStatus,
    /// The model that wrote it, as its agent names it; `None`: not a reply, or not known.
    pub model_id: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}
