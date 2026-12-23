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
    /// The block of the reply that a `Delta` or a `Rewritten` is about.
    pub part_id: Option<String>,
    pub event: AgentEvent,
}

/// Something of a turn, where it happened.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TurnItem {
    /// A block of the reply's text, so far.
    Text { part_id: Option<String>, text: String },
    /// What the agent did, as it last was: one per tool, and one for its tasks.
    Event(AgentEvent),
}

/// A turn of a thread. Events change it only through [`TurnSnapshot::add`], here and in whoever
/// follows them, so both have the same.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TurnSnapshot {
    /// The reply.
    pub message_id: String,
    /// `Streaming` while it runs.
    pub status: MessageStatus,
    /// In the order they began. New ones go at the end, so the place of one never changes.
    pub items: Vec<TurnItem>,
    /// The `Approval`s and `Question`s nobody answered yet, oldest first. In a turn that failed they
    /// expired: nobody waits for their answer any more.
    pub requests: Vec<AgentEvent>,
}

/// A thread as it was right after its event `last_event`.
#[derive(Debug, Clone, Default)]
pub struct ThreadSnapshot {
    /// By `sequence`; the running reply has the text up to `last_event`.
    pub messages: Vec<Message>,
    /// `0`: nothing happened since the service started.
    pub last_event: u64,
    /// The turns since the service started, oldest first; the last one may run, and has every
    /// event up to `last_event`.
    pub turns: Vec<TurnSnapshot>,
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
    pub fn new(message_id: String) -> Self {
        Self {
            message_id,
            status: MessageStatus::Streaming,
            items: Vec::new(),
            requests: Vec::new(),
        }
    }

    pub fn is_running(&self) -> bool {
        self.status == MessageStatus::Streaming
    }

    /// The reply's text so far.
    pub fn text(&self) -> String {
        self.items
            .iter()
            .filter_map(|item| match item {
                TurnItem::Text { text, .. } => Some(text.as_str()),
                TurnItem::Event(_) => None,
            })
            .collect()
    }

    /// Adds an event; `part_id` is the block of a text.
    pub fn add(&mut self, part_id: Option<&str>, event: &AgentEvent) {
        match event {
            AgentEvent::Started => {}
            AgentEvent::Delta { text } => self.block(part_id).push_str(text),
            AgentEvent::Rewritten { text } => self.block(part_id).clone_from(text),
            AgentEvent::Tool { id, .. } => self.put(event, |known| {
                matches!(known, AgentEvent::Tool { id: known, .. } if known == id)
            }),
            AgentEvent::Tasks { .. } => {
                self.put(event, |known| matches!(known, AgentEvent::Tasks { .. }));
            }
            AgentEvent::Status { .. }
            | AgentEvent::Attention { .. }
            | AgentEvent::Answered { .. }
            | AgentEvent::FilesChanged { .. } => self.put(event, |_| false),
            AgentEvent::Approval { .. } | AgentEvent::Question { .. } => {
                self.requests.push(event.clone());
            }
            AgentEvent::AttentionResolved { id } => {
                self.requests.retain(|event| event.request_id() != Some(id));
            }
            AgentEvent::Completed => self.end(MessageStatus::Completed),
            AgentEvent::Error { .. } => self.end(MessageStatus::Failed),
            AgentEvent::Cancelled => self.end(MessageStatus::Interrupted),
        }
    }

    /// The text of block `part_id`, new at the end if there is none.
    fn block(&mut self, part_id: Option<&str>) -> &mut String {
        let known = self.items.iter().position(|item| match item {
            TurnItem::Text { part_id: known, .. } => known.as_deref() == part_id,
            TurnItem::Event(_) => false,
        });
        let index = known.unwrap_or_else(|| {
            self.items.push(TurnItem::Text {
                part_id: part_id.map(str::to_owned),
                text: String::new(),
            });
            self.items.len() - 1
        });
        match &mut self.items[index] {
            TurnItem::Text { text, .. } => text,
            TurnItem::Event(_) => unreachable!("it is a text"),
        }
    }

    /// Puts `event` in the place of the one it updates, or at the end.
    fn put(&mut self, event: &AgentEvent, updates: impl Fn(&AgentEvent) -> bool) {
        let known = self.items.iter_mut().find_map(|item| match item {
            TurnItem::Event(known) if updates(known) => Some(known),
            _ => None,
        });
        match known {
            Some(known) => known.clone_from(event),
            None => self.items.push(TurnItem::Event(event.clone())),
        }
    }

    /// It ended, with `status`.
    pub fn end(&mut self, status: MessageStatus) {
        self.status = status;
        if status != MessageStatus::Failed {
            self.requests.clear();
        }
    }
}

/// The turns of every thread.
#[derive(Default)]
pub(super) struct Turns(HashMap<String, Thread>);

#[derive(Default)]
struct Thread {
    last_event: u64,
    turns: Vec<TurnSnapshot>,
}

impl Turns {
    /// Numbers `event` and adds it to its turn. `None`: it belongs to a reply that already ended
    /// or was followed by another one, so it changes nothing and nobody should see it.
    pub fn record(
        &mut self,
        conversation_id: &str,
        message_id: &str,
        part_id: Option<String>,
        event: AgentEvent,
    ) -> Option<AgentNotification> {
        let thread = self.0.entry(conversation_id.to_owned()).or_default();
        if matches!(event, AgentEvent::Started) {
            thread.turns.push(TurnSnapshot::new(message_id.to_owned()));
        }
        let turn = thread
            .turns
            .last_mut()
            .filter(|turn| turn.message_id == message_id && turn.is_running())?;
        turn.add(part_id.as_deref(), &event);
        thread.last_event += 1;
        Some(AgentNotification {
            conversation_id: conversation_id.to_owned(),
            message_id: message_id.to_owned(),
            number: thread.last_event,
            part_id,
            event,
        })
    }

    /// The last event of a thread and its turns.
    pub fn of(&self, conversation_id: &str) -> (u64, Vec<TurnSnapshot>) {
        self.0
            .get(conversation_id)
            .map(|thread| (thread.last_event, thread.turns.clone()))
            .unwrap_or_default()
    }
}

impl ThreadSnapshot {
    /// `messages`, read after `turns` were taken: they may already have more text of the running
    /// reply than its events told, or not say yet that a reply ended (it could not be saved).
    pub(super) fn new(
        mut messages: Vec<Message>,
        last_event: u64,
        turns: Vec<TurnSnapshot>,
    ) -> Self {
        if let Some(turn) = turns.last()
            && let Some(reply) = messages
                .iter_mut()
                .find(|message| message.id == turn.message_id)
        {
            if turn.is_running() {
                reply.content = turn.text();
                reply.status = MessageStatus::Streaming;
            } else if reply.status == MessageStatus::Streaming {
                reply.status = turn.status;
            }
        }
        Self {
            messages,
            last_event,
            turns,
        }
    }
}
