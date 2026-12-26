//! Follows a thread's run, open or not (HU #28). The saved history and the live events can arrive
//! in any order, and overlap: every event has a number, the history says the last one it
//! includes, and [`Chat::receive`] and [`Chat::load`] apply each one once and in order.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::time::{Duration, Instant};

use talo_core::agents::AgentEvent;
use talo_core::models::{Conversation, MessageRole, MessageStatus};
use talo_core::services::agent::AgentNotification;
use talo_core::services::turns::{ThreadSnapshot, TurnSnapshot};

use crate::{ANSWER_PAUSE, Chat, requests};

/// Where a [`Chat`] is in its thread's events.
#[derive(Debug, Clone, Default)]
pub(crate) struct Live {
    /// The last event its messages include.
    last_event: u64,
    /// Its messages are the thread's: loaded, or sent from here. Events wait until they are.
    loaded: bool,
    /// The reply the events may change: the last one started, until it ends.
    reply: Option<String>,
    /// Events that arrived before the ones they follow.
    held: BTreeMap<u64, AgentNotification>,
    /// A reply started that is not among the messages.
    incomplete: bool,
    /// The requests answered from here: a history read just before does not bring them back.
    answered: HashSet<String>,
    /// Those of them whose answer did not reach the agent: nothing waits for it, but if the agent
    /// failed they show as expired.
    lost: HashSet<String>,
    /// When a request took the place of one that went away without my answer.
    replaced: Option<Instant>,
    /// What is marked in each question of the requests, not sent yet, by request.
    drafts: HashMap<String, Vec<requests::Draft>>,
    /// The last reply when a message was sent: what expired with it is not shown any more.
    dismissed: Option<String>,
    /// When it began here, with the first message of a new thread: the field comes from there.
    born: Option<Instant>,
    /// The last message sent from here, by index, and when: it comes in.
    entrance: Option<(usize, Instant)>,
    /// `Chat::error` is about the last load, so the next one clears it.
    load_failed: bool,
}

impl Chat {
    pub(crate) fn new(conversation: Conversation) -> Self {
        Self {
            conversation,
            messages: Vec::new(),
            work: Default::default(),
            error: None,
            markdown: Vec::new(),
            pictures: Default::default(),
            live: Live::default(),
            waves: Default::default(),
        }
    }

    /// The number of the last event shown, `0` without any.
    pub fn last_event(&self) -> u64 {
        self.live.last_event
    }

    /// The requests that the run waits to be answered, oldest first.
    pub(crate) fn waiting(&self) -> impl Iterator<Item = &AgentEvent> {
        let reply = self.live.reply.as_ref();
        self.requests(move |turn| turn.is_running() && Some(&turn.message_id) == reply)
            .filter(|event| !self.live.answered.contains(id_of(event)))
    }

    /// Those that nobody waits for any more, because the agent failed or the app died: until the next
    /// message.
    pub(crate) fn expired(&self) -> impl Iterator<Item = &AgentEvent> {
        let dismissed = self.live.dismissed.as_ref();
        // A later message may have no turn: one that was kept as the app closed.
        let last = self.messages.last().map(|message| &message.id);
        self.requests(move |turn| {
            let id = Some(&turn.message_id);
            !turn.is_running() && id != dismissed && id == last
        })
        .filter(|event| {
            let id = id_of(event);
            !self.live.answered.contains(id) || self.live.lost.contains(id)
        })
    }

    /// The requests of the last turn, if it is `one`.
    fn requests(&self, one: impl Fn(&TurnSnapshot) -> bool) -> impl Iterator<Item = &AgentEvent> {
        let turn = self.work.last().filter(|turn| one(turn));
        turn.into_iter().flat_map(|turn| &turn.requests)
    }

    /// The oldest request just took the place of another one: a click may be meant for that one.
    pub(crate) fn just_replaced(&self) -> bool {
        self.live
            .replaced
            .is_some_and(|replaced| replaced.elapsed() < ANSWER_PAUSE)
    }

    /// The answer to a request did not reach the agent.
    pub(crate) fn lose(&mut self, request_id: String) {
        self.live.lost.insert(request_id);
    }

    /// What is marked in the questions of a request; the last ones may be missing.
    pub(crate) fn drafts(&self, request_id: &str) -> &[requests::Draft] {
        self.live.drafts.get(request_id).map_or(&[], Vec::as_slice)
    }

    pub(crate) fn draft_mut(&mut self, request_id: &str, question: usize) -> &mut requests::Draft {
        let drafts = self.live.drafts.entry(request_id.to_owned()).or_default();
        if drafts.len() <= question {
            drafts.resize_with(question + 1, Default::default);
        }
        &mut drafts[question]
    }

    /// An event was missed, so the history must be loaded again.
    pub(crate) fn is_behind(&self) -> bool {
        self.live.incomplete || !self.live.held.is_empty()
    }

    /// Applies `notification` when it is the next one. One already included is ignored; one that
    /// comes too early waits for the history. A reply's start needs nothing before it.
    pub(crate) fn receive(&mut self, notification: AgentNotification) {
        if notification.number > self.live.last_event {
            self.live.held.insert(notification.number, notification);
        }
        self.release();
    }

    /// Shows the thread as it was loaded, then the events after it. While it runs, a history that
    /// says nothing new changes nothing: it could lack the message just sent.
    pub(crate) fn load(&mut self, thread: ThreadSnapshot, running: bool) {
        if std::mem::take(&mut self.live.load_failed) {
            self.error = None;
        }
        let shown = self.live.last_event;
        if self.live.loaded && (thread.last_event < shown || running && thread.last_event == shown)
        {
            return;
        }
        self.messages = thread.messages;
        self.messages.sort_by_key(|message| message.sequence);
        self.work.load(thread.turns);
        self.live.last_event = thread.last_event;
        self.live.loaded = true;
        self.live.incomplete = false;
        // A reply without events is one of before the agents started here.
        let streaming = self
            .messages
            .last()
            .filter(|message| message.status == MessageStatus::Streaming);
        if let Some(reply) = streaming.filter(|reply| self.work.turn(&reply.id).is_none()) {
            self.work.resume(reply.id.clone(), reply.content.clone());
        }
        let running = self.work.last().filter(|turn| turn.is_running());
        self.live.reply = running.map(|turn| turn.message_id.clone());
        self.parse_markdown();
        self.release();
    }

    /// Shows `error`, or none, in place of the last one.
    pub(crate) fn set_error(&mut self, error: Option<String>) {
        self.error = error;
        self.live.load_failed = false;
    }

    /// Shows `error` unless there is one that says more: any but a failed load.
    pub(crate) fn add_error(&mut self, error: String) {
        if self.error.is_none() || self.live.load_failed {
            self.set_error(Some(error));
        }
    }

    /// The history could not be loaded. The error of a message says more than this one.
    pub(crate) fn load_failed(&mut self, error: String) {
        if self.error.is_none() {
            self.error = Some(error);
            self.live.load_failed = true;
        }
    }

    /// A message was sent from here, the one before the last: its reply is the next one to start.
    pub(crate) fn sent(&mut self) {
        self.live.entrance = self.messages.len().checked_sub(2).map(|sent| (sent, Instant::now()));
        self.live.loaded = true;
        self.live.reply = None;
        self.live.dismissed = self.work.last().map(|turn| turn.message_id.clone());
        self.live.answered.clear();
        self.live.lost.clear();
        self.live.drafts.clear();
        self.set_error(None);
    }

    /// It was a new thread until now.
    pub(crate) fn begin(&mut self) {
        self.live.born = Some(Instant::now());
    }

    pub(crate) fn born(&self) -> Option<Instant> {
        self.live.born
    }

    /// When the last message was sent from here.
    pub(crate) fn sent_at(&self) -> Option<Instant> {
        self.live.entrance.map(|(_, start)| start)
    }

    /// When message `index` was sent, if it is the last one sent from here.
    pub(crate) fn entrance(&self, index: usize) -> Option<Instant> {
        self.live.entrance.filter(|(sent, _)| *sent == index).map(|(_, start)| start)
    }

    /// Its run ended: nothing waits for an answer, and nothing changes its reply. The history says
    /// it too, but later. `took` is how long it was here; the history has the time that is saved.
    pub(crate) fn ended(&mut self, failed: bool, took: Option<Duration>) {
        if let Some(turn) = self.work.last_mut()
            && self.live.reply.as_ref() == Some(&turn.message_id)
        {
            turn.took = turn.took.or(took);
        }
        if let Some(turn) = self.work.last_mut().filter(|turn| turn.is_running()) {
            turn.end(if failed {
                MessageStatus::Failed
            } else {
                MessageStatus::Interrupted
            });
        }
        self.live.reply = None;
    }

    /// Whether it is kept while another thread is open: it runs, or has an error to show. Without
    /// a run, its messages are loaded again when it opens.
    pub(crate) fn keep(&mut self, running: bool) -> bool {
        if !running {
            self.messages.clear();
            self.markdown.clear();
            self.work = Default::default();
            self.live.loaded = false;
        }
        running || self.error.is_some() && !self.live.load_failed
    }

    /// Notes that a request was answered, so it is not again; whether it was waiting.
    pub(crate) fn answer(&mut self, request_id: &str) -> bool {
        let waits = self
            .waiting()
            .any(|event| event.request_id() == Some(request_id));
        if waits {
            self.live.answered.insert(request_id.to_owned());
        }
        waits
    }

    /// Applies the events that can be: the next ones, or a reply's start.
    fn release(&mut self) {
        while self.live.loaded
            && let Some((&number, notification)) = self.live.held.first_key_value()
        {
            let included = number <= self.live.last_event;
            if !included
                && number != self.live.last_event + 1
                && notification.event != AgentEvent::Started
            {
                return;
            }
            let notification = self.live.held.remove(&number);
            if let Some(notification) = notification.filter(|_| !included) {
                self.live.last_event = number;
                self.apply(notification);
            }
        }
    }

    fn apply(&mut self, notification: AgentNotification) {
        let first = self.waiting().next().map(|event| id_of(event).to_owned());
        self.apply_event(notification);
        let next = self.waiting().next().map(id_of);
        if first.is_some() && next.is_some() && first.as_deref() != next {
            self.live.replaced = Some(Instant::now());
        }
    }

    fn apply_event(&mut self, notification: AgentNotification) {
        let id = notification.message_id;
        if notification.event == AgentEvent::Started {
            self.work.start(&id);
            // The empty reply shown since the message was sent has no id yet.
            if let Some(reply) = self.messages.last_mut().filter(|message| {
                matches!(message.role, MessageRole::Assistant)
                    && message.status == MessageStatus::Streaming
                    && message.id.is_empty()
            }) {
                reply.id.clone_from(&id);
            }
            self.live.incomplete = self.messages.last().is_none_or(|last| last.id != id);
            self.live.reply = Some(id);
            return;
        }
        // Said late by an earlier reply.
        if self.live.reply.as_ref() != Some(&id) {
            return;
        }
        let Some(turn) = self.work.last_mut().filter(|turn| turn.message_id == id) else {
            return;
        };
        turn.add(notification.part_id.as_deref(), &notification.event);
        let is_text = matches!(
            notification.event,
            AgentEvent::Delta { .. } | AgentEvent::Rewritten { .. }
        );
        if is_text
            && let Some(reply) = self
                .messages
                .last_mut()
                .filter(|message| message.id == id && message.status == MessageStatus::Streaming)
        {
            reply.content = turn.text();
        }
        match notification.event {
            AgentEvent::Model { id: model } => {
                if let Some(reply) = self.messages.iter_mut().rfind(|message| message.id == id) {
                    reply.model_id = Some(model);
                }
            }
            AgentEvent::Delta { .. }
            | AgentEvent::Approval { .. }
            | AgentEvent::Question { .. }
            | AgentEvent::AttentionResolved { .. } => {}
            AgentEvent::Rewritten { .. } => {
                self.work.forget_texts(&id);
                self.parse_last();
            }
            // It may be the first row, that splits the text.
            _ => self.parse_last(),
        }
    }
}

fn id_of(request: &AgentEvent) -> &str {
    request.request_id().unwrap_or_default()
}
