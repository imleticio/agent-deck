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

#[derive(Default)]
struct Changed {
    items: BTreeSet<usize>,
    requests: bool,
}

/// A running turn, and what of it is not saved yet.
pub(super) struct Record {
    conversation_id: String,
    started_at: SystemTime,
    turn: TurnSnapshot,
    /// What changed since it was last given to save.
    changed: Changed,
    /// What is being saved, until it is known whether it was.
    in_flight: Option<Changed>,
    /// Something changed that is not left for the next time.
    due: bool,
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
            changed: Changed::default(),
            in_flight: None,
            // The turn itself.
            due: true,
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

    /// Adds an event. More of a text is not one to save by itself: it goes with the next item, and
    /// until then it is in the message.
    pub fn add(&mut self, part_id: Option<&str>, event: &AgentEvent) {
        let items = self.turn.items.len();
        match self.turn.add(part_id, event) {
            Change::Nothing => {}
            Change::Item(index) => {
                self.changed.items.insert(index);
                self.due |= index == items || matches!(self.turn.items[index], TurnItem::Event(_));
            }
            Change::Requests | Change::End => {
                self.changed.requests = true;
                self.due = true;
            }
        }
    }

    /// What to save now, if there is something and nothing else is being saved.
    /// [`Record::landed`] says how it went.
    pub fn next_save(&mut self) -> Option<TurnChanges> {
        if !self.due || self.in_flight.is_some() {
            return None;
        }
        self.due = false;
        let changed = std::mem::take(&mut self.changed);
        let requests = changed.requests.then_some(&*self.turn.requests);
        let changes = self.changes(&changed.items, requests, None);
        self.in_flight = Some(changed);
        Some(changes)
    }

    /// Whether the last [`Record::next_save`] was `saved`. If not, it goes with the next change.
    pub fn landed(&mut self, saved: bool) {
        if let Some(changed) = self.in_flight.take().filter(|_| !saved) {
            self.changed.items.extend(changed.items);
            self.changed.requests |= changed.requests;
        }
    }

    /// The last save of the turn, that took `took` and ends with `event`: all that is not known to
    /// be saved.
    pub fn ending(&self, event: &AgentEvent, took: Duration) -> TurnChanges {
        let mut items = self.changed.items.clone();
        items.extend(self.in_flight.iter().flat_map(|changed| &changed.items));
        // Only in a turn that failed there is something that expired.
        let expired = match event {
            AgentEvent::Error { .. } => &*self.turn.requests,
            _ => &[],
        };
        self.changes(&items, Some(expired), Some(took))
    }

    fn changes(
        &self,
        items: &BTreeSet<usize>,
        requests: Option<&[AgentEvent]>,
        took: Option<Duration>,
    ) -> TurnChanges {
        let row = |&position: &usize| write(position, &self.turn.items[position]);
        TurnChanges {
            conversation_id: self.conversation_id.clone(),
            message_id: self.turn.message_id.clone(),
            started_at: self.started_at,
            took,
            items: items.iter().map(row).collect(),
            requests: requests.map(|requests| {
                let requests = requests.iter().enumerate();
                requests.map(|(at, request)| write_event(at, request)).collect()
            }),
        }
    }

    /// Something could not be saved: whether it is the first time in the turn.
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
