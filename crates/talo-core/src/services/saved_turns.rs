//! How a turn is saved (HU #32): one row per item, written when it starts and when it changes, and
//! never for a piece of text. The text of the reply is in its message; a turn only says how much of
//! it each item has. What is saved are this app's own types, as JSON with a version, so a row that
//! cannot be read is still a row.

use std::collections::BTreeSet;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::agents::AgentEvent;
use crate::database::{StoredTurn, TurnChanges, TurnRow};
use crate::models::{Message, MessageStatus};
use crate::services::activity::OUTPUT_NOT_SAVED;
use crate::services::turns::{Change, TurnItem, TurnSnapshot};

/// The format of the JSON. A change that this code could not read needs another number.
const VERSION: i64 = 1;

/// The characters of the longest output that is kept whole, and of the start and the end of a
/// longer one.
const WHOLE_OUTPUT: usize = 8_000;
const OUTPUT_START: usize = 2_000;
const OUTPUT_END: usize = 6_000;

/// Once the outputs of a turn take more bytes than this, those of its next actions are not kept.
const TURN_OUTPUT: usize = 1_000_000;

/// A text of the reply: its next `chars` characters.
#[derive(Serialize, Deserialize)]
struct SavedText {
    part_id: Option<String>,
    chars: usize,
}

/// A running turn, and what of it is not saved yet.
pub(super) struct Record {
    conversation_id: String,
    started_at: SystemTime,
    turn: TurnSnapshot,
    /// The items that changed since they were saved.
    changed: BTreeSet<usize>,
    requests_changed: bool,
    /// The turn has its row.
    saved: bool,
    /// It was told that it could not be saved.
    told: bool,
}

impl Record {
    pub fn new(conversation_id: String, message_id: String, started_at: SystemTime) -> Self {
        let since_epoch = started_at.duration_since(UNIX_EPOCH).unwrap_or_default();
        Self {
            conversation_id,
            started_at: UNIX_EPOCH + as_stored(since_epoch),
            turn: TurnSnapshot::new(message_id),
            changed: BTreeSet::new(),
            requests_changed: false,
            saved: false,
            told: false,
        }
    }

    pub fn requests(&self) -> &[AgentEvent] {
        &self.turn.requests
    }

    /// Leaves in `event` what is kept of its output, so the turn is the same now and after a
    /// restart.
    pub fn limit(&self, event: &mut AgentEvent) {
        let AgentEvent::Tool {
            id,
            output: Some(output),
            ..
        } = event
        else {
            return;
        };
        if let Some(short) = shortened(output) {
            *output = short;
        }
        let mut kept = 0;
        for item in &self.turn.items {
            if let TurnItem::Event(AgentEvent::Tool {
                id: other,
                output: Some(other_output),
                ..
            }) = item
            {
                if other != id {
                    kept += other_output.len();
                } else if other_output == output {
                    // Said again: it was kept, or not, then.
                    return;
                }
            }
        }
        if kept > TURN_OUTPUT && !output.trim().is_empty() {
            *output = OUTPUT_NOT_SAVED.into();
        }
    }

    /// Adds an event; whether it is one to save now. More of a text is not: it goes with the next
    /// item, and until then it is in the message.
    pub fn add(&mut self, part_id: Option<&str>, event: &AgentEvent) -> bool {
        let items = self.turn.items.len();
        match self.turn.add(part_id, event) {
            Change::Nothing => false,
            Change::Item(index) => {
                self.changed.insert(index);
                index == items || matches!(self.turn.items[index], TurnItem::Event(_))
            }
            Change::Requests | Change::End => {
                self.requests_changed = true;
                true
            }
        }
    }

    /// What is not saved yet; `took` once the turn ended. `None`: nothing.
    pub fn changes(&self, took: Option<Duration>) -> Option<TurnChanges> {
        if self.saved && self.changed.is_empty() && !self.requests_changed && took.is_none() {
            return None;
        }
        let row = |(position, item)| write(position, item);
        let requests = || {
            let requests = self.turn.requests.iter().enumerate();
            requests
                .map(|(at, request)| write_event(at, request))
                .collect()
        };
        Some(TurnChanges {
            conversation_id: self.conversation_id.clone(),
            message_id: self.turn.message_id.clone(),
            started_at: self.started_at,
            took,
            items: self
                .changed
                .iter()
                .map(|&position| (position, &self.turn.items[position]))
                .map(row)
                .collect(),
            requests: self.requests_changed.then(requests),
        })
    }

    /// The last [`Record::changes`] were saved.
    pub fn saved(&mut self) {
        self.saved = true;
        self.changed.clear();
        self.requests_changed = false;
    }

    /// They were not: they stay for the next time. Whether it is the first failure of the turn.
    pub fn failed(&mut self) -> bool {
        !std::mem::replace(&mut self.told, true)
    }

    /// How long it has taken.
    pub fn elapsed(&self) -> Duration {
        as_stored(self.started_at.elapsed().unwrap_or_default())
    }
}

/// `time` as precise as it is stored, so it reads the same after a restart.
fn as_stored(time: Duration) -> Duration {
    Duration::new(time.as_secs(), time.subsec_micros() * 1_000)
}

/// The start and the end of an `output` that is too long; `None` if it is not.
fn shortened(output: &str) -> Option<String> {
    // As many bytes as characters, at least.
    if output.len() <= WHOLE_OUTPUT {
        return None;
    }
    let count = output.chars().count();
    if count <= WHOLE_OUTPUT {
        return None;
    }
    let start = byte_of(output, OUTPUT_START);
    let end = byte_of(output, count - OUTPUT_END);
    let hidden = count - OUTPUT_START - OUTPUT_END;
    Some(format!(
        "{}\nOutput shortened: {hidden} characters hidden\n{}",
        &output[..start],
        &output[end..]
    ))
}

/// Where character `index` of `text` starts; its end if it has fewer.
fn byte_of(text: &str, index: usize) -> usize {
    text.char_indices()
        .nth(index)
        .map_or(text.len(), |(at, _)| at)
}

fn write(position: usize, item: &TurnItem) -> TurnRow {
    match item {
        TurnItem::Text { part_id, text } => {
            let saved = SavedText {
                part_id: part_id.clone(),
                chars: text.chars().count(),
            };
            TurnRow {
                position,
                kind: "text".into(),
                state: None,
                version: VERSION,
                content: serde_json::to_string(&saved).unwrap_or_default(),
            }
        }
        TurnItem::Event(event) => write_event(position, event),
        // Nothing that runs has one.
        TurnItem::Unknown { kind, state } => TurnRow {
            position,
            kind: kind.clone(),
            state: state.clone(),
            version: 0,
            content: String::new(),
        },
    }
}

/// `type` and the state of an action have their own columns, and are only there.
fn write_event(position: usize, event: &AgentEvent) -> TurnRow {
    let mut content = serde_json::to_value(event).unwrap_or_default();
    let mut take = |key| match content.as_object_mut()?.remove(key)? {
        Value::String(text) => Some(text),
        _ => None,
    };
    let state = matches!(event, AgentEvent::Tool { .. })
        .then(|| take("state"))
        .flatten();
    TurnRow {
        position,
        kind: take("type").unwrap_or_default(),
        state,
        version: VERSION,
        content: content.to_string(),
    }
}

/// `None`: this version cannot read it.
fn read_event(row: &TurnRow) -> Option<AgentEvent> {
    if row.version != VERSION {
        return None;
    }
    let mut content: Value = serde_json::from_str(&row.content).ok()?;
    let fields = content.as_object_mut()?;
    fields.insert("type".into(), row.kind.clone().into());
    if let Some(state) = &row.state {
        fields.insert("state".into(), state.clone().into());
    }
    serde_json::from_value(content).ok()
}

/// The turn of `reply` as it was saved.
pub(super) fn restore(stored: StoredTurn, reply: &Message) -> TurnSnapshot {
    let mut turn = TurnSnapshot::new(stored.message_id);
    turn.status = reply.status;
    turn.took = stored.took;
    let unknown = |row: TurnRow| TurnItem::Unknown {
        kind: row.kind,
        state: row.state,
    };
    let mut text = reply.content.as_str();
    let mut last_text = None;
    for row in stored.items {
        let saved_text = (row.kind == "text" && row.version == VERSION)
            .then(|| serde_json::from_str::<SavedText>(&row.content).ok())
            .flatten();
        let item = if let Some(SavedText { part_id, chars }) = saved_text {
            let (this, rest) = text.split_at(byte_of(text, chars));
            text = rest;
            last_text = Some(turn.items.len());
            TurnItem::Text {
                part_id,
                text: this.into(),
            }
        } else {
            match read_event(&row) {
                Some(
                    event @ (AgentEvent::Tool { .. }
                    | AgentEvent::Tasks { .. }
                    | AgentEvent::Status { .. }
                    | AgentEvent::Attention { .. }
                    | AgentEvent::Answered { .. }
                    | AgentEvent::FilesChanged { .. }),
                ) => TurnItem::Event(event),
                _ => unknown(row),
            }
        };
        turn.items.push(item);
    }
    for row in stored.requests {
        match read_event(&row) {
            Some(event) if event.request_id().is_some() => turn.requests.push(event),
            _ => turn.items.push(unknown(row)),
        }
    }
    // What came after the last time the turn was saved is of its last text. The whole message is
    // always shown.
    if !text.is_empty() {
        match last_text.map(|index| &mut turn.items[index]) {
            Some(TurnItem::Text { text: last, .. }) => last.push_str(text),
            _ => turn.items.push(TurnItem::Text {
                part_id: None,
                text: text.into(),
            }),
        }
    }
    // The end of a turn could not be saved: nothing of a reply that ended well waits.
    if turn.status == MessageStatus::Completed {
        turn.requests.clear();
    }
    turn
}
