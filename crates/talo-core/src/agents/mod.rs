pub mod claude;
pub mod opencode;

use std::pin::Pin;
use std::time::Duration;

use async_trait::async_trait;
use futures_util::Stream;
use serde::{Deserialize, Serialize};

use crate::errors::{AppError, AppResult};

pub type EventStream = Pin<Box<dyn Stream<Item = AppResult<AgentUpdate>> + Send>>;

/// How long a run may take before it counts as failed.
#[derive(Debug, Clone, Copy)]
pub struct RunLimits {
    /// Without any event.
    pub silence: Duration,
    /// In all.
    pub total: Duration,
}

pub struct AgentUpdate {
    pub session_id: String,
    pub message_id: Option<String>,
    pub part_id: Option<String>,
    pub snapshot: bool,
    pub response_model: Option<(String, String)>,
    pub event: AgentEvent,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AgentEvent {
    Started,
    /// More text at the end of a block of the reply.
    Delta {
        text: String,
    },
    /// A block's whole text: what came before changed.
    Rewritten {
        text: String,
    },
    /// `state` is `pending`, `running`, `completed` or `error`. `action` says what it does; with
    /// `subagent`, `title` is what it was asked for.
    Tool {
        id: String,
        name: String,
        state: String,
        action: String,
        title: String,
        path: Option<String>,
        command: Option<String>,
        output: Option<String>,
        #[serde(rename = "exitCode")]
        exit_code: Option<i64>,
        /// The files it changed.
        files: Vec<String>,
    },
    /// The whole list.
    Tasks {
        tasks: Vec<AgentTask>,
    },
    Status {
        text: String,
    },
    Attention {
        id: String,
        title: String,
        detail: Option<String>,
    },
    /// The agent waits for the user to approve or decline this: [`AgentAdapter::respond`].
    /// Ends with an `AttentionResolved` with its id, or with the run.
    Approval {
        id: String,
        title: String,
        /// What would run or change, whole.
        detail: String,
    },
    AttentionResolved {
        id: String,
    },
    FilesChanged {
        files: Vec<String>,
    },
    Completed,
    Error {
        message: String,
    },
    Cancelled,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct AgentTask {
    pub id: String,
    pub label: String,
    /// `pending`, `active`, `completed` or `cancelled`.
    pub state: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentInfo {
    pub name: &'static str,
    pub installed: bool,
    pub available: bool,
    pub version: Option<String>,
    pub endpoint: Option<String>,
    /// Why messages cannot be sent, and what to do; `None` if they can.
    pub problem: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentModel {
    pub provider_id: String,
    pub provider_name: String,
    pub model_id: String,
    pub name: String,
    pub variants: Vec<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentModelChoice {
    pub provider_id: String,
    pub model_id: String,
    pub variant: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct AgentSkill {
    pub name: String,
    pub description: String,
    pub location: String,
    #[serde(default, skip_serializing)]
    pub content: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PromptContext {
    pub directory: Option<String>,
    #[serde(default)]
    pub files: Vec<String>,
    #[serde(default)]
    pub skills: Vec<String>,
}

#[derive(Debug, Default)]
pub struct PromptAttachments {
    /// The project folder, for agents that run in it.
    pub directory: Option<String>,
    pub files: Vec<(String, String)>,
    pub instructions: Vec<String>,
}

#[async_trait]
pub trait AgentAdapter: Send + Sync {
    /// The agent as stored with each conversation.
    fn provider(&self) -> &'static str;
    /// The agent's name as shown.
    fn name(&self) -> &'static str;
    /// `None`: a run may wait as long as it needs, for instance for an approval.
    fn limits(&self) -> Option<RunLimits> {
        None
    }
    async fn info(&self) -> AppResult<AgentInfo>;
    async fn ensure_available(&self) -> AppResult<()>;
    async fn models(&self) -> AppResult<Vec<AgentModel>>;
    async fn skills(&self, directory: Option<&str>) -> AppResult<Vec<AgentSkill>>;
    async fn files(&self, directory: &str, query: &str) -> AppResult<Vec<String>>;
    async fn create_session(&self, title: &str) -> AppResult<String>;
    async fn get_session(&self, id: &str) -> AppResult<String>;
    async fn send_message(
        &self,
        session: &str,
        content: &str,
        model: Option<&AgentModelChoice>,
    ) -> AppResult<()>;
    async fn send_with_attachments(
        &self,
        session: &str,
        content: &str,
        model: Option<&AgentModelChoice>,
        attachments: &PromptAttachments,
    ) -> AppResult<()>;
    /// Answers an [`AgentEvent::Approval`].
    async fn respond(&self, _session: &str, _request: &str, _allow: bool) -> AppResult<()> {
        Err(AppError::new(
            "unsupported",
            format!("{} does not take approvals here", self.name()),
        ))
    }
    /// Stops the session's run, letting the agent save it.
    async fn cancel(&self, session: &str) -> AppResult<()>;
    /// Ends the session's run by force, when [`AgentAdapter::cancel`] takes too long. If it is
    /// dropped before it is done, the next call ends what is left.
    async fn kill(&self, _session: &str) -> AppResult<()> {
        Err(AppError::new(
            "unsupported",
            format!("{} cannot be stopped by force", self.name()),
        ))
    }
    async fn events(&self) -> AppResult<EventStream>;
    /// Stops every run and ends what the adapter started.
    async fn shutdown(&self) -> AppResult<()>;
}
