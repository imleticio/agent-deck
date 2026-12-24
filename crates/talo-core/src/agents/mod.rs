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
    /// `state` is `pending`, `running`, `completed`, `error`, `declined` by the user, or
    /// `interrupted`: the app ended before it did. `action` says what it does; with `subagent`,
    /// `title` is what it was asked for.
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
        /// The user was asked for it, and approved it.
        #[serde(default)]
        approved: bool,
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
        /// `None`: the agent itself, or nobody knows.
        subagent: Option<Subagent>,
    },
    /// The agent waits for the user to answer these, all together, or to skip them:
    /// [`AgentAdapter::respond`]. Ends as an `Approval` does.
    Question {
        id: String,
        questions: Vec<Question>,
        subagent: Option<Subagent>,
    },
    /// What the user said to one question of request `id`. `answer` is what they chose and wrote, as
    /// the agent got it; `None`: they skipped it.
    Answered {
        id: String,
        question: String,
        answer: Option<String>,
    },
    AttentionResolved {
        id: String,
    },
    FilesChanged {
        files: Vec<String>,
    },
    /// What the turn did could not be saved. The service tells it, once per turn at most; no agent.
    NotSaved {
        reason: String,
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

impl AgentEvent {
    /// The id of what waits for an answer: an `Approval` or a `Question`.
    pub fn request_id(&self) -> Option<&str> {
        match self {
            Self::Approval { id, .. } | Self::Question { id, .. } => Some(id),
            _ => None,
        }
    }
}

/// A subagent that asks for something.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct Subagent {
    /// What it was started for, if it is known.
    pub description: Option<String>,
}

/// A question with options. Text that is none of them is an answer too.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct Question {
    pub text: String,
    pub options: Vec<QuestionOption>,
    /// Whether it takes several answers.
    pub multiple: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct QuestionOption {
    pub label: String,
    /// Empty if there is none.
    pub description: String,
}

/// What the user answers to a request.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Answer {
    /// To an [`AgentEvent::Approval`].
    Approve,
    Decline,
    /// To an [`AgentEvent::Question`]: for each of its questions, in order, the options chosen and
    /// the text written.
    Choices(Vec<Vec<String>>),
    Skip,
}

impl From<bool> for Answer {
    /// Whether an approval is given.
    fn from(allow: bool) -> Self {
        if allow { Self::Approve } else { Self::Decline }
    }
}

impl Question {
    /// Whether `answer` is one: something, and only one thing unless it takes several.
    pub fn accepts(&self, answer: &[String]) -> bool {
        !answer.is_empty()
            && (self.multiple || answer.len() == 1)
            && answer.iter().all(|text| !text.trim().is_empty())
    }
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

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentModel {
    pub provider_id: String,
    pub provider_name: String,
    pub model_id: String,
    pub name: String,
    /// The levels of effort it takes, in the agent's order; empty if it has none.
    pub variants: Vec<String>,
}

/// The kind of the error of an agent that did not give its models: whether one still exists is not
/// known then.
pub const MODELS_UNKNOWN: &str = "models_unknown";

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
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
    /// Whether the user can choose the model of a thread, from [`AgentAdapter::models`].
    fn picks_models(&self) -> bool {
        false
    }
    async fn info(&self) -> AppResult<AgentInfo>;
    async fn ensure_available(&self) -> AppResult<()>;
    /// Asked for on every message with a chosen model.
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
    /// Answers an [`AgentEvent::Approval`] or an [`AgentEvent::Question`]. An error means that the
    /// agent did not get the answer.
    async fn respond(&self, _session: &str, _request: &str, _answer: Answer) -> AppResult<()> {
        Err(AppError::new(
            "unsupported",
            format!("{} does not take answers here", self.name()),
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
