//! What a turn shows of the agent's work (HU #30): its texts and one row per action, or per group of
//! them, in the order they happened. Pure: a UI only draws it.

use std::collections::BTreeSet;
use std::ops::Range;
use std::path::{Component, Path, PathBuf};
use std::time::Duration;

use crate::agents::{AgentEvent, AgentTask, Question};
use crate::models::MessageStatus;
use crate::services::turns::{TurnItem, TurnSnapshot};

/// What an action does; actions of one kind in a row are one [`Row`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Command,
    Read,
    Change,
    Tool,
    /// One subagent: they are not grouped.
    Subagent,
    /// The agent's list of tasks.
    Tasks,
    /// One question to the user, with their answer or expired.
    Question,
    /// An approval that expired, or something that this version cannot read.
    Other,
}

/// What an action that the user approved says when it is open.
pub const APPROVED: &str = "Approved";

/// The output of an action, when its turn has too many to keep it.
pub const OUTPUT_NOT_SAVED: &str = "Output not saved: this turn is too large";

/// The state of a request that nobody waits for any more.
const EXPIRED: &str = "Expired";

/// What a row that this version cannot read says, and why, when it is open.
const UNKNOWN: &str = "Unknown activity";
const UNKNOWN_DETAIL: &str = "Damaged, or saved by another version of agent-deck";

/// The longest answer that a row says in its note; a longer one is cut with its question.
const MAX_ANSWER_NOTE: usize = 40;

/// How an action is, or the worst of a group.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Running,
    Done,
    Failed,
    /// The user did not let it.
    Declined,
    /// The turn ended before it did.
    Stopped,
    /// The app ended before it did.
    Interrupted,
}

/// Something a turn shows. `item` is the place in [`TurnSnapshot::items`] where it starts, which
/// does not change while the turn goes on; the requests that expired go on counting after them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Entry {
    /// The text between two rows.
    Text {
        item: usize,
        text: String,
    },
    /// Something the agent says about the turn, not in its reply.
    Note(String),
    Row(Row),
}

/// One line for one action or several.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub item: usize,
    pub kind: Kind,
    pub state: State,
    /// What it is: `Ran 3 commands`.
    pub label: String,
    /// How it went, when it has to be said: `· 1 failed`. Apart, so that a UI can cut a long label
    /// and still say it.
    pub note: String,
    /// The items it sums up.
    pub actions: Vec<usize>,
}

/// An action, or a task, in an open row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Detail<'a> {
    pub item: usize,
    /// The command, the path or the task, whole.
    pub title: &'a str,
    /// `None`: it said nothing (yet). Of a task, its state.
    pub output: Option<&'a str>,
    pub state: State,
    /// The user was asked for it, and approved it.
    pub approved: bool,
}

/// What `turn` shows, in order. Paths inside `folder`, the thread's, are relative to it.
pub fn entries(turn: &TurnSnapshot, folder: Option<&Path>) -> Vec<Entry> {
    // It did not happen, so it is not one of `Ran 3 commands`.
    let is_declined = |item| state(turn, item) == State::Declined;
    let mut entries: Vec<Entry> = Vec::new();
    for (item, content) in turn.items.iter().enumerate() {
        let event = match content {
            TurnItem::Text { text, .. } => {
                match entries.last_mut() {
                    Some(Entry::Text { text: before, .. }) => before.push_str(text),
                    // Nothing to see: it does not split a group.
                    _ if text.trim().is_empty() => {}
                    _ => entries.push(Entry::Text {
                        item,
                        text: text.clone(),
                    }),
                }
                continue;
            }
            TurnItem::Unknown { .. } => {
                entries.push(Entry::Row(Row::new(item, Kind::Other)));
                continue;
            }
            TurnItem::Event(event) => event,
        };
        match event {
            AgentEvent::Status { text } => entries.push(Entry::Note(text.clone())),
            AgentEvent::Attention { title, .. } => entries.push(Entry::Note(title.clone())),
            AgentEvent::Tasks { tasks } if !tasks.is_empty() => {
                entries.push(Entry::Row(Row::new(item, Kind::Tasks)));
            }
            AgentEvent::Answered { .. } => {
                entries.push(Entry::Row(Row::new(item, Kind::Question)));
            }
            AgentEvent::Tool { action, .. } => {
                let kind = kind(action);
                // A note is neither a text nor an action: it does not split a group.
                let last = entries
                    .iter_mut()
                    .rev()
                    .find(|entry| !matches!(entry, Entry::Note(_)));
                match last {
                    Some(Entry::Row(row))
                        if row.kind == kind
                            && kind != Kind::Subagent
                            && !is_declined(row.item)
                            && !is_declined(item) =>
                    {
                        row.actions.push(item);
                    }
                    _ => entries.push(Entry::Row(Row::new(item, kind))),
                }
            }
            _ => {}
        }
    }
    for (index, request) in expired(turn).iter().enumerate() {
        let kind = match request {
            AgentEvent::Question { .. } => Kind::Question,
            _ => Kind::Other,
        };
        entries.push(Entry::Row(Row::new(turn.items.len() + index, kind)));
    }
    for entry in &mut entries {
        if let Entry::Row(row) = entry {
            describe(turn, row, folder);
        }
    }
    entries
}

/// Which of the `entries` of an ended turn are left when its work folds: its last text, whole.
pub fn last_text(entries: &[Entry]) -> Range<usize> {
    let is_text = |entry: &Entry| matches!(entry, Entry::Text { .. });
    let Some(last) = entries.iter().rposition(is_text) else {
        return 0..0;
    };
    let work = entries[..last]
        .iter()
        .rposition(|entry| matches!(entry, Entry::Row(_)));
    let after = work.map_or(0, |work| work + 1);
    let first = entries[after..=last].iter().position(is_text);
    after + first.unwrap_or_default()..last + 1
}

/// How a turn that used tools ended, after `took`: `Worked for 2m 10s · 1 failed`, or
/// `Worked · 1 failed` if that is not known. `None` while it runs, or without tools.
pub fn outcome(turn: &TurnSnapshot, took: impl Into<Option<Duration>>) -> Option<String> {
    let how = match turn.status {
        MessageStatus::Streaming => return None,
        MessageStatus::Completed => "Worked",
        MessageStatus::Interrupted => "Stopped",
        MessageStatus::Failed => "Failed",
    };
    let took = match (turn.status, took.into()) {
        (_, None) => String::new(),
        (MessageStatus::Completed, Some(took)) => format!(" for {}", duration(took)),
        (_, Some(took)) => format!(" after {}", duration(took)),
    };
    let mut worked = !expired(turn).is_empty();
    let mut failed = 0;
    for (item, content) in turn.items.iter().enumerate() {
        match content {
            TurnItem::Event(AgentEvent::Tool { .. }) | TurnItem::Unknown { .. } => {
                worked = true;
                failed += usize::from(state(turn, item) == State::Failed);
            }
            TurnItem::Event(AgentEvent::Tasks { .. } | AgentEvent::Answered { .. }) => {
                worked = true;
            }
            _ => {}
        }
    }
    let failed = match failed {
        0 => String::new(),
        failed => format!(" · {failed} failed"),
    };
    worked.then(|| format!("{how}{took}{failed}"))
}

/// What an ended turn asked and nobody answered.
fn expired(turn: &TurnSnapshot) -> &[AgentEvent] {
    if turn.is_running() {
        &[]
    } else {
        &turn.requests
    }
}

/// Whether there is something else than text to show in `turn`.
pub fn has_rows(turn: &TurnSnapshot) -> bool {
    let is_text = |item: &TurnItem| matches!(item, TurnItem::Text { .. });
    !turn.items.iter().all(is_text) || !expired(turn).is_empty()
}

/// The files that an ended turn changed, once each, as the agent told them: what its commands
/// changed is not there. Relative to `folder` inside it.
pub fn changed(turn: &TurnSnapshot, folder: Option<&Path>) -> Vec<String> {
    let mut changed = Vec::new();
    if turn.is_running() {
        return changed;
    }
    for item in &turn.items {
        // A tool that failed has none; a subagent that failed has what it did change.
        let TurnItem::Event(AgentEvent::Tool { files, .. } | AgentEvent::FilesChanged { files }) =
            item
        else {
            continue;
        };
        for file in files {
            let file = shown_path(file, folder);
            if !changed.contains(&file) {
                changed.push(file);
            }
        }
    }
    changed
}

/// `Changed 2 files`.
pub fn changed_label(files: usize) -> String {
    format!("Changed {}", count_files(files))
}

/// `45s`, `2m 10s` or `1h 5m`.
pub fn duration(time: Duration) -> String {
    let seconds = time.as_secs();
    let (hours, minutes) = (seconds / 3600, seconds / 60 % 60);
    if hours > 0 {
        format!("{hours}h {minutes}m")
    } else if minutes > 0 {
        format!("{minutes}m {}s", seconds % 60)
    } else {
        format!("{seconds}s")
    }
}

impl Row {
    fn new(item: usize, kind: Kind) -> Self {
        Self {
            item,
            kind,
            state: State::Done,
            label: String::new(),
            note: String::new(),
            actions: vec![item],
        }
    }

    /// `Ran 3 commands · 1 failed`.
    pub fn line(&self) -> String {
        if self.note.is_empty() {
            self.label.clone()
        } else {
            format!("{} {}", self.label, self.note)
        }
    }
}

/// The actions of `row`, or its tasks, for when it is open.
pub fn details<'a>(turn: &'a TurnSnapshot, row: &Row) -> Vec<Detail<'a>> {
    if let Some(AgentEvent::Tasks { tasks }) = event(turn, row.item) {
        let detail = |task: &'a AgentTask| Detail {
            item: row.item,
            title: &task.label,
            output: Some(match task.state.as_str() {
                "active" => "In progress",
                "completed" => "Completed",
                "cancelled" => "Cancelled",
                _ => "Pending",
            }),
            state: State::Done,
            approved: false,
        };
        return tasks.iter().map(detail).collect();
    }
    let said = |title, output| Detail {
        item: row.item,
        title,
        output: Some(output),
        state: state(turn, row.item),
        approved: false,
    };
    match event(turn, row.item) {
        Some(AgentEvent::Answered {
            question, answer, ..
        }) => return vec![said(question, answer.as_deref().unwrap_or("Skipped"))],
        Some(AgentEvent::Approval { detail, .. }) => return vec![said(detail, EXPIRED)],
        Some(AgentEvent::Question { questions, .. }) => {
            let question = |question: &'a Question| said(&question.text, EXPIRED);
            return questions.iter().map(question).collect();
        }
        _ => {}
    }
    if let Some(TurnItem::Unknown { kind, .. }) = turn.items.get(row.item) {
        return vec![said(kind, UNKNOWN_DETAIL)];
    }
    row.actions
        .iter()
        .filter_map(|&item| {
            let AgentEvent::Tool {
                title,
                path,
                command,
                output,
                approved,
                ..
            } = event(turn, item)?
            else {
                return None;
            };
            Some(Detail {
                item,
                title: command.as_ref().or(path.as_ref()).unwrap_or(title),
                output: output.as_deref().filter(|text| !text.trim().is_empty()),
                state: state(turn, item),
                approved: *approved,
            })
        })
        .collect()
}

/// What happened at `item`; after the items, a request that expired.
fn event(turn: &TurnSnapshot, item: usize) -> Option<&AgentEvent> {
    match turn.items.get(item) {
        Some(TurnItem::Event(event)) => Some(event),
        Some(TurnItem::Text { .. } | TurnItem::Unknown { .. }) => None,
        None => expired(turn).get(item - turn.items.len()),
    }
}

fn kind(action: &str) -> Kind {
    match action {
        "command" => Kind::Command,
        "read" => Kind::Read,
        "edit" | "write" | "create" | "delete" => Kind::Change,
        "subagent" => Kind::Subagent,
        _ => Kind::Tool,
    }
}

fn state(turn: &TurnSnapshot, item: usize) -> State {
    if let Some(TurnItem::Unknown { state, .. }) = turn.items.get(item) {
        return match state.as_deref() {
            Some("error") => State::Failed,
            _ => State::Done,
        };
    }
    match event(turn, item) {
        Some(AgentEvent::Tool { state, .. }) => match state.as_str() {
            "completed" => State::Done,
            "error" => State::Failed,
            "declined" => State::Declined,
            "interrupted" => State::Interrupted,
            _ if turn.is_running() => State::Running,
            _ => State::Stopped,
        },
        Some(AgentEvent::Approval { .. } | AgentEvent::Question { .. }) => State::Stopped,
        _ => State::Done,
    }
}

/// Gives `row` its state, its label and its note.
fn describe(turn: &TurnSnapshot, row: &mut Row, folder: Option<&Path>) {
    let states: Vec<State> = row.actions.iter().map(|&item| state(turn, item)).collect();
    let count = |state| states.iter().filter(|&&other| other == state).count();
    let (failed, stopped) = (count(State::Failed), count(State::Stopped));
    let interrupted = count(State::Interrupted);
    row.state = if count(State::Running) > 0 {
        State::Running
    } else if failed > 0 {
        State::Failed
    } else if stopped > 0 {
        State::Stopped
    } else if interrupted > 0 {
        State::Interrupted
    } else {
        State::Done
    };
    if states[0] == State::Declined {
        row.state = State::Declined;
        row.label = format!("Declined · {}", subject(turn, row, folder));
        return;
    }
    match row.kind {
        Kind::Question | Kind::Other => {
            describe_answer(turn, row);
            return;
        }
        Kind::Tasks => {
            row.label = tasks_label(turn, row.item);
            return;
        }
        Kind::Subagent => {
            let how = match row.state {
                State::Running => "Running",
                State::Done => "Done",
                State::Failed => "Failed",
                State::Declined => "Declined",
                State::Stopped => "Stopped",
                State::Interrupted => "Interrupted",
            };
            row.label = name(turn, row.item);
            row.note = format!("· {how}");
            return;
        }
        _ => {}
    }
    if interrupted == states.len() {
        row.label = subject(turn, row, folder);
        row.note = "· Interrupted".into();
        return;
    }
    let verb = match (row.state, row.kind) {
        _ if stopped == states.len() => "Stopped",
        (State::Running, Kind::Command) => "Running",
        (State::Running, Kind::Read) => "Reading",
        (State::Running, Kind::Change) => "Changing",
        (State::Running, _) => "Using",
        (_, Kind::Command) => "Ran",
        (_, Kind::Read) => "Read",
        (_, Kind::Change) => "Changed",
        _ => "Used",
    };
    let several = states.len() > 1;
    row.label = format!("{verb} {}", subject(turn, row, folder));
    let mut notes = Vec::new();
    let counts = [
        (failed, "failed"),
        (stopped, "stopped"),
        (interrupted, "interrupted"),
    ];
    for (count, what) in counts {
        if count == 0 || stopped == states.len() {
            continue;
        }
        notes.push(if several {
            format!("· {count} {what}")
        } else {
            format!("· {what}")
        });
    }
    row.note = notes.join(" ");
}

/// `Answered · Which database? · PostgreSQL`, or `Skipped · Which database?`. Without an answer,
/// `Expired · Run this command? · touch a.txt`.
fn describe_answer(turn: &TurnSnapshot, row: &mut Row) {
    let (question, answer) = match event(turn, row.item) {
        Some(AgentEvent::Answered {
            question, answer, ..
        }) => (question, answer),
        Some(AgentEvent::Approval { title, detail, .. }) => {
            row.label = format!("{EXPIRED} · {title}");
            let detail = one_line(detail);
            // The first line of an input may be only a brace.
            if detail.contains(char::is_alphanumeric) {
                row.label = format!("{} · {detail}", row.label);
            }
            return;
        }
        Some(AgentEvent::Question { questions, .. }) => {
            let question = questions.first().map(|question| one_line(&question.text));
            row.label = format!("{EXPIRED} · {}", question.unwrap_or_default());
            return;
        }
        _ => {
            row.label = UNKNOWN.into();
            if row.state == State::Failed {
                row.note = "· failed".into();
            }
            return;
        }
    };
    let question = one_line(question);
    let Some(answer) = answer else {
        row.label = format!("Skipped · {question}");
        return;
    };
    let answer = one_line(answer);
    row.label = format!("Answered · {question}");
    if answer.chars().count() > MAX_ANSWER_NOTE {
        row.label = format!("{} · {answer}", row.label);
    } else {
        row.note = format!("· {answer}");
    }
}

/// What the actions of `row` are about: its command, file or tool, or how many there are.
fn subject(turn: &TurnSnapshot, row: &Row, folder: Option<&Path>) -> String {
    let several = row.actions.len() > 1;
    match row.kind {
        Kind::Command if several => format!("{} commands", row.actions.len()),
        Kind::Tool if several => format!("{} tools", row.actions.len()),
        Kind::Command
        | Kind::Tool
        | Kind::Subagent
        | Kind::Tasks
        | Kind::Question
        | Kind::Other => name(turn, row.item),
        Kind::Read | Kind::Change => {
            let mut files = BTreeSet::new();
            for &item in &row.actions {
                let Some(AgentEvent::Tool {
                    path, files: many, ..
                }) = event(turn, item)
                else {
                    continue;
                };
                match (many.as_slice(), path) {
                    ([], Some(path)) => {
                        files.insert(shown_path(path, folder));
                    }
                    ([], None) => {
                        files.insert(name(turn, item));
                    }
                    (many, _) => files.extend(many.iter().map(|path| shown_path(path, folder))),
                }
            }
            match files.first() {
                Some(file) if !several && files.len() == 1 => file.clone(),
                _ => count_files(files.len()),
            }
        }
    }
}

/// `Tasks 2/5`, and the one in progress.
fn tasks_label(turn: &TurnSnapshot, item: usize) -> String {
    let Some(AgentEvent::Tasks { tasks }) = event(turn, item) else {
        return String::new();
    };
    let done = tasks
        .iter()
        .filter(|task| task.state == "completed")
        .count();
    let active = tasks.iter().find(|task| task.state == "active");
    let active = active.map_or(String::new(), |task| format!(" · {}", task.label));
    format!("Tasks {done}/{}{active}", tasks.len())
}

fn count_files(count: usize) -> String {
    format!("{count} file{}", if count == 1 { "" } else { "s" })
}

/// The command of an action, or its title, in one line.
fn name(turn: &TurnSnapshot, item: usize) -> String {
    let Some(AgentEvent::Tool { title, command, .. }) = event(turn, item) else {
        return String::new();
    };
    one_line(command.as_ref().unwrap_or(title))
}

/// The first line of `text`, that says if there are more.
fn one_line(text: &str) -> String {
    let text = text.trim();
    match text.split_once('\n') {
        Some((first, _)) => format!("{} …", first.trim_end()),
        None => text.to_owned(),
    }
}

/// `path` relative to `folder` when it is inside it, else as it is.
fn shown_path(path: &str, folder: Option<&Path>) -> String {
    let Some(folder) = folder else {
        return path.to_owned();
    };
    let folder = normal(folder);
    match normal(&folder.join(path)).strip_prefix(&folder) {
        Ok(inside) if !inside.as_os_str().is_empty() => inside.display().to_string(),
        _ => path.to_owned(),
    }
}

/// `path` without its `.` and `..`, by its text only: the file may not exist any more.
fn normal(path: &Path) -> PathBuf {
    let mut normal = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                normal.pop();
            }
            part => normal.push(part),
        }
    }
    normal
}
