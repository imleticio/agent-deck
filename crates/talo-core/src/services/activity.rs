//! What a turn shows of the agent's work (HU #30): its texts and one row per action, or per group of
//! them, in the order they happened. Pure: a UI only draws it.

use std::collections::BTreeSet;
use std::path::{Component, Path, PathBuf};

use crate::agents::AgentEvent;
use crate::services::turns::{TurnItem, TurnSnapshot};

/// What an action does; actions of one kind in a row are one [`Row`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Command,
    Read,
    Change,
    Tool,
}

/// How an action is, or the worst of a group.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Running,
    Done,
    Failed,
    /// The turn ended before it did.
    Stopped,
}

/// Something a turn shows. `item` is the place in [`TurnSnapshot::items`] where it starts, which
/// does not change while the turn goes on.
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
    /// `Ran 3 commands · 1 failed`.
    pub label: String,
    /// The items it sums up.
    pub actions: Vec<usize>,
}

/// An action in an open row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Detail<'a> {
    pub item: usize,
    /// The command or the path, whole.
    pub title: &'a str,
    /// `None`: it said nothing (yet).
    pub output: Option<&'a str>,
    pub state: State,
}

/// What `turn` shows, in order. Paths inside `folder`, the thread's, are relative to it.
pub fn entries(turn: &TurnSnapshot, folder: Option<&Path>) -> Vec<Entry> {
    let mut entries: Vec<Entry> = Vec::new();
    for (item, content) in turn.items.iter().enumerate() {
        let event = match content {
            TurnItem::Text { text, .. } => {
                match entries.last_mut() {
                    Some(Entry::Text { text: before, .. }) => before.push_str(text),
                    _ => entries.push(Entry::Text {
                        item,
                        text: text.clone(),
                    }),
                }
                continue;
            }
            TurnItem::Event(event) => event,
        };
        match event {
            AgentEvent::Status { text } => entries.push(Entry::Note(text.clone())),
            AgentEvent::Attention { title, .. } => entries.push(Entry::Note(title.clone())),
            AgentEvent::Tasks { tasks } => {
                let labels: Vec<&str> = tasks.iter().map(|task| task.label.as_str()).collect();
                entries.push(Entry::Note(format!("Tasks: {}", labels.join(", "))));
            }
            AgentEvent::Tool { action, .. } => {
                let kind = kind(action);
                // A note is neither a text nor an action: it does not split a group.
                let last = entries
                    .iter_mut()
                    .rev()
                    .find(|entry| !matches!(entry, Entry::Note(_)));
                match last {
                    Some(Entry::Row(row)) if row.kind == kind => row.actions.push(item),
                    _ => entries.push(Entry::Row(Row {
                        item,
                        kind,
                        state: State::Done,
                        label: String::new(),
                        actions: vec![item],
                    })),
                }
            }
            _ => {}
        }
    }
    for entry in &mut entries {
        if let Entry::Row(row) = entry {
            describe(turn, row, folder);
        }
    }
    entries
}

/// The actions of `row`, for when it is open.
pub fn details<'a>(turn: &'a TurnSnapshot, row: &Row) -> Vec<Detail<'a>> {
    row.actions
        .iter()
        .filter_map(|&item| {
            let AgentEvent::Tool {
                title,
                path,
                command,
                output,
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
            })
        })
        .collect()
}

fn event(turn: &TurnSnapshot, item: usize) -> Option<&AgentEvent> {
    match turn.items.get(item)? {
        TurnItem::Event(event) => Some(event),
        TurnItem::Text { .. } => None,
    }
}

fn kind(action: &str) -> Kind {
    match action {
        "command" => Kind::Command,
        "read" => Kind::Read,
        "edit" | "write" | "create" | "delete" => Kind::Change,
        _ => Kind::Tool,
    }
}

fn state(turn: &TurnSnapshot, item: usize) -> State {
    match event(turn, item) {
        Some(AgentEvent::Tool { state, .. }) => match state.as_str() {
            "completed" => State::Done,
            "error" => State::Failed,
            _ if turn.is_running() => State::Running,
            _ => State::Stopped,
        },
        _ => State::Done,
    }
}

/// Gives `row` its state and its label.
fn describe(turn: &TurnSnapshot, row: &mut Row, folder: Option<&Path>) {
    let states: Vec<State> = row.actions.iter().map(|&item| state(turn, item)).collect();
    let count = |state| states.iter().filter(|&&other| other == state).count();
    let (failed, stopped) = (count(State::Failed), count(State::Stopped));
    row.state = if count(State::Running) > 0 {
        State::Running
    } else if failed > 0 {
        State::Failed
    } else if stopped > 0 {
        State::Stopped
    } else {
        State::Done
    };
    let verb = match (row.state, row.kind) {
        _ if stopped == states.len() => "Stopped",
        (State::Running, Kind::Command) => "Running",
        (State::Running, Kind::Read) => "Reading",
        (State::Running, Kind::Change) => "Changing",
        (State::Running, Kind::Tool) => "Using",
        (_, Kind::Command) => "Ran",
        (_, Kind::Read) => "Read",
        (_, Kind::Change) => "Changed",
        (_, Kind::Tool) => "Used",
    };
    let several = states.len() > 1;
    row.label = format!("{verb} {}", subject(turn, row, folder));
    for (count, what) in [(failed, "failed"), (stopped, "stopped")] {
        if count == 0 || stopped == states.len() {
            continue;
        }
        row.label.push_str(&if several {
            format!(" · {count} {what}")
        } else {
            format!(" · {what}")
        });
    }
}

/// What the actions of `row` are about: its command, file or tool, or how many there are.
fn subject(turn: &TurnSnapshot, row: &Row, folder: Option<&Path>) -> String {
    let several = row.actions.len() > 1;
    match row.kind {
        Kind::Command if several => format!("{} commands", row.actions.len()),
        Kind::Tool if several => format!("{} tools", row.actions.len()),
        Kind::Command | Kind::Tool => name(turn, row.item),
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

fn count_files(count: usize) -> String {
    format!("{count} file{}", if count == 1 { "" } else { "s" })
}

/// The command of an action, or its title, in one line.
fn name(turn: &TurnSnapshot, item: usize) -> String {
    let Some(AgentEvent::Tool { title, command, .. }) = event(turn, item) else {
        return String::new();
    };
    let text = command.as_ref().unwrap_or(title).trim();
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
