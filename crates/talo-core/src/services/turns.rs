//! What happened in each thread's turn (HU #28): every event gets the next number of its thread
//! and is added to a snapshot of the turn. Whoever loads a thread gets its messages as they were
//! at `last_event`, so it applies the later events only, whatever arrives first.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::agents::AgentEvent;
use crate::models::{Message, MessageStatus};

/// An event of a thread's run, numbered.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentNotification {
    pub conversation_id: String,
    /// The reply it belongs to.
    pub message_id: String,
    /// Its place in the thread: 1, 2, 3, …, across turns, while the service lives.
    pub number: u64,
    pub event: AgentEvent,
}

/// The last turn of a thread, with every event up to [`ThreadSnapshot::last_event`].
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TurnSnapshot {
    /// The reply.
    pub message_id: String,
    /// `Streaming` while it runs.
    pub status: MessageStatus,
    /// The reply's text so far.
    pub text: String,
    /// What the agent did, in order: one event per tool, as it last was.
    pub activity: Vec<AgentEvent>,
    /// The approvals nobody answered yet, oldest first.
    pub approvals: Vec<AgentEvent>,
}

/// A thread as it was right after its event `last_event`.
#[derive(Debug, Clone, Default)]
pub struct ThreadSnapshot {
    /// By `sequence`; the running reply has the text up to `last_event`.
    pub messages: Vec<Message>,
    /// `0`: nothing happened since the service started.
    pub last_event: u64,
    pub turn: Option<TurnSnapshot>,
}

impl From<Vec<Message>> for ThreadSnapshot {
    /// A thread without events.
    fn from(messages: Vec<Message>) -> Self {
        Self {
            messages,
            ..Self::default()
        }
    }
}

impl TurnSnapshot {
    fn new(message_id: String) -> Self {
        Self {
            message_id,
            status: MessageStatus::Streaming,
            text: String::new(),
            activity: Vec::new(),
            approvals: Vec::new(),
        }
    }

    pub fn is_running(&self) -> bool {
        self.status == MessageStatus::Streaming
    }

    fn add(&mut self, event: &AgentEvent) {
        match event {
            AgentEvent::Started => {}
            AgentEvent::Delta { text } => self.text.push_str(text),
            AgentEvent::Rewritten { text } => self.text.clone_from(text),
            AgentEvent::Tool { id, .. } => {
                let known = self.activity.iter_mut().find(
                    |event| matches!(event, AgentEvent::Tool { id: known, .. } if known == id),
                );
                match known {
                    Some(known) => *known = event.clone(),
                    None => self.activity.push(event.clone()),
                }
            }
            AgentEvent::Tasks { .. }
            | AgentEvent::Status { .. }
            | AgentEvent::Attention { .. }
            | AgentEvent::FilesChanged { .. } => self.activity.push(event.clone()),
            AgentEvent::Approval { .. } => self.approvals.push(event.clone()),
            AgentEvent::AttentionResolved { id } => self.approvals.retain(
                |event| !matches!(event, AgentEvent::Approval { id: waiting, .. } if waiting == id),
            ),
            AgentEvent::Completed => self.end(MessageStatus::Completed),
            AgentEvent::Error { .. } => self.end(MessageStatus::Failed),
            AgentEvent::Cancelled => self.end(MessageStatus::Interrupted),
        }
    }

    fn end(&mut self, status: MessageStatus) {
        self.status = status;
        self.approvals.clear();
    }
}

/// The turns of every thread.
#[derive(Default)]
pub(super) struct Turns(HashMap<String, Thread>);

#[derive(Default)]
struct Thread {
    last_event: u64,
    turn: Option<TurnSnapshot>,
}

impl Turns {
    /// Numbers `event` and adds it to its turn. `None`: it belongs to a reply that already ended
    /// or was followed by another one, so it changes nothing and nobody should see it.
    pub fn record(
        &mut self,
        conversation_id: &str,
        message_id: &str,
        event: AgentEvent,
    ) -> Option<AgentNotification> {
        let thread = self.0.entry(conversation_id.to_owned()).or_default();
        if matches!(event, AgentEvent::Started) {
            thread.turn = Some(TurnSnapshot::new(message_id.to_owned()));
        }
        let turn = thread
            .turn
            .as_mut()
            .filter(|turn| turn.message_id == message_id && turn.is_running())?;
        turn.add(&event);
        thread.last_event += 1;
        Some(AgentNotification {
            conversation_id: conversation_id.to_owned(),
            message_id: message_id.to_owned(),
            number: thread.last_event,
            event,
        })
    }

    /// The last event of a thread and its last turn.
    pub fn last(&self, conversation_id: &str) -> (u64, Option<TurnSnapshot>) {
        self.0
            .get(conversation_id)
            .map(|thread| (thread.last_event, thread.turn.clone()))
            .unwrap_or_default()
    }
}

impl ThreadSnapshot {
    /// `messages`, read after `turn` was taken: they may already have more text of the running
    /// reply than its events told, or not say yet that a reply ended (it could not be saved).
    pub(super) fn new(
        mut messages: Vec<Message>,
        last_event: u64,
        turn: Option<TurnSnapshot>,
    ) -> Self {
        if let Some(turn) = &turn
            && let Some(reply) = messages
                .iter_mut()
                .find(|message| message.id == turn.message_id)
        {
            if turn.is_running() {
                reply.content.clone_from(&turn.text);
                reply.status = MessageStatus::Streaming;
            } else if reply.status == MessageStatus::Streaming {
                reply.status = turn.status;
            }
        }
        Self {
            messages,
            last_event,
            turn,
        }
    }
}
