//! What the agent does, among the texts of its reply (HU #30). What each row says comes from
//! `talo_core::services::activity`; here it is drawn, opened and folded.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::time::Duration;

use iced::widget::{button, column, container, markdown, row, scrollable, space, text};
use iced::{Center, Element, Fill, Padding, Task, font};
use talo_core::models::{Message as ChatMessage, MessageStatus};
use talo_core::services::activity::{self, Detail, Entry, Kind, Row, State};
use talo_core::services::turns::{TurnItem, TurnSnapshot};

use crate::icons::{Icon, icon};
use crate::motion;
use crate::reading::{CopyKey, Reading, copy_button};
use crate::ring;
use crate::tail::tail;
use crate::{App, Chat, Message, Parsed, styles};

/// The most an open row takes; then it scrolls.
pub const DETAIL_HEIGHT: f32 = 288.0;

pub const NO_OUTPUT: &str = "No output";

/// Something of a turn.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Key {
    /// The id of the reply.
    turn: String,
    /// The place where it starts among the turn's items; `None`: all that the turn did.
    item: Option<usize>,
}

#[derive(Debug, Clone)]
pub enum Event {
    /// A click on a row, or on the line of an ended turn: opens or folds it.
    Toggle(Key),
}

/// The turns of a thread, as the numbered events and the history tell them.
#[derive(Debug, Clone, Default)]
pub(crate) struct Work {
    turns: Vec<TurnSnapshot>,
    /// The open rows, and the ended turns that show all they did.
    open: HashSet<Key>,
    /// The turn that ran when the reader left the end. It does not fold when it ends, but when
    /// they are back: it would move what they read.
    held: Option<String>,
    /// The parsed markdown of the texts of the turns with rows.
    texts: HashMap<Key, Parsed>,
}

impl Work {
    /// The turns as the history has them; what is open stays open.
    pub(crate) fn load(&mut self, turns: Vec<TurnSnapshot>) {
        self.turns = turns;
        self.texts.clear();
    }

    /// Reply `id` started.
    pub(crate) fn start(&mut self, id: &str) {
        self.turns.push(TurnSnapshot::new(id.to_owned()));
    }

    /// Reply `id` goes on, with the text it had.
    pub(crate) fn resume(&mut self, id: String, text: String) {
        let mut turn = TurnSnapshot::new(id);
        let part_id = None;
        turn.items.push(TurnItem::Text { part_id, text });
        self.turns.push(turn);
    }

    pub(crate) fn last(&self) -> Option<&TurnSnapshot> {
        self.turns.last()
    }

    pub(crate) fn last_mut(&mut self) -> Option<&mut TurnSnapshot> {
        self.turns.last_mut()
    }

    /// The messages follow the new text, or are being read somewhere else.
    pub(crate) fn hold(&mut self, following: bool) {
        if following {
            self.held = None;
        } else if let Some(turn) = self.last().filter(|turn| turn.is_running()) {
            self.held = Some(turn.message_id.clone());
        }
    }

    pub(crate) fn turn(&self, id: &str) -> Option<&TurnSnapshot> {
        self.turns.iter().find(|turn| turn.message_id == id)
    }

    /// The turn of reply `id` if it has anything else than text.
    pub(crate) fn rows_of(&self, id: &str) -> Option<&TurnSnapshot> {
        self.turn(id).filter(|turn| activity::has_rows(turn))
    }

    /// Why what reply `id` did could not be saved.
    pub(crate) fn not_saved(&self, id: &str) -> Option<&str> {
        self.turn(id)?.not_saved.as_deref()
    }

    /// Parses every text that is not parsed yet.
    pub(crate) fn parse(&mut self) {
        for turn in &self.turns {
            parse_texts(turn, &mut self.texts);
        }
    }

    /// The same, of the last turn only: the others do not change.
    pub(crate) fn parse_last(&mut self) {
        if let Some(turn) = self.turns.last() {
            parse_texts(turn, &mut self.texts);
        }
    }

    /// The texts of reply `id` changed, so they are parsed again.
    pub(crate) fn forget_texts(&mut self, id: &str) {
        self.texts.retain(|key, _| key.turn != id);
    }
}

/// Text only grows, so one with the length of its parse has not changed.
fn parse_texts(turn: &TurnSnapshot, texts: &mut HashMap<Key, Parsed>) {
    if !activity::has_rows(turn) {
        return;
    }
    for entry in activity::entries(turn, None) {
        let Entry::Text { item, text } = entry else {
            continue;
        };
        let key = key(turn, Some(item));
        if texts
            .get(&key)
            .is_none_or(|parsed| parsed.source_len != text.len())
        {
            let parsed = Parsed {
                items: markdown::parse(&text).collect(),
                source_len: text.len(),
            };
            texts.insert(key, parsed);
        }
    }
}

fn key(turn: &TurnSnapshot, item: Option<usize>) -> Key {
    Key {
        turn: turn.message_id.clone(),
        item,
    }
}

impl Chat {
    /// `reading`: how it is being read.
    pub(crate) fn toggle(&mut self, event: Event, reading: &mut Reading) -> Task<Message> {
        let Event::Toggle(key) = event;
        let runs = |turn: &TurnSnapshot| turn.message_id == key.turn && turn.is_running();
        // Following is for what the agent adds: this would hide what was clicked.
        let place = if self.work.last().is_some_and(runs) {
            Task::none()
        } else {
            reading.stay()
        };
        let open = &mut self.work.open;
        if !open.remove(&key) {
            open.insert(key);
        }
        place
    }
}

impl App {
    pub(crate) fn work(&mut self, event: Event) -> Task<Message> {
        match &mut self.chat {
            Some(chat) => chat.toggle(event, &mut self.reading),
            None => Task::none(),
        }
    }

    /// The rows and notes of the open thread's last turn, as they read.
    pub fn activity(&self) -> Vec<String> {
        let Some((chat, turn)) = self
            .chat
            .as_ref()
            .and_then(|chat| Some((chat, chat.work.last()?)))
        else {
            return Vec::new();
        };
        activity::entries(turn, self.folder(chat))
            .into_iter()
            .filter_map(|entry| match entry {
                Entry::Text { .. } => None,
                Entry::Note(note) => Some(note),
                Entry::Row(row) => Some(row.line()),
            })
            .collect()
    }

    /// Where the agent of `chat` runs: its repo, or the folder talo-core gives to the threads
    /// without one.
    fn folder<'a>(&'a self, chat: &'a Chat) -> Option<&'a Path> {
        match &chat.conversation.repository_path {
            Some(path) => Some(Path::new(path)),
            None => self.scratch.as_deref(),
        }
    }

    /// `Working for 2m 10s`, while the thread `id` runs.
    pub(crate) fn working_view<'a>(&self, id: &str) -> Option<Element<'a, Message>> {
        let time = activity::duration(self.elapsed(id)?);
        let label = text(format!("Working for {time}")).size(12);
        let p = self.palette;
        let spinner = ring::spinner(12.0, p.working, self.moves());
        let label = motion::shimmer(label, p.muted_foreground, p.foreground, self.moves());
        let line = row![spinner, label];
        Some(line.spacing(6).align_y(Center).into())
    }

    /// Whether `message` of `chat` is the reply of a run that has nothing to show yet, and it is not
    /// me who is waited for.
    pub(crate) fn is_silent(&self, chat: &Chat, message: &ChatMessage) -> bool {
        let turn = chat.work.rows_of(&message.id);
        message.status == MessageStatus::Streaming
            && self.running.contains_key(&chat.conversation.id)
            && message.content.trim().is_empty()
            && turn.is_none_or(|turn| activity::entries(turn, None).is_empty())
            && chat.waiting().next().is_none()
    }

    /// How long `turn` of `chat` took, if it is known: until the history says it, what its run has.
    fn took(&self, chat: &Chat, turn: &TurnSnapshot) -> Option<Duration> {
        let id = &chat.conversation.id;
        let run = self.running.get(id)?;
        (run.reply.as_ref() == Some(&turn.message_id)).then(|| self.elapsed(id))?
    }

    /// The reply of `turn`, message `message` of `chat`: its texts with the rows between them.
    /// Once it ends, only its last text, below the line that opens the rest, and its files.
    pub(crate) fn work_view<'a>(
        &'a self,
        chat: &'a Chat,
        message: usize,
        turn: &'a TurnSnapshot,
    ) -> Element<'a, Message> {
        let folder = self.folder(chat);
        let mut entries = activity::entries(turn, folder);
        let mut reply = column![].spacing(10).width(Fill);
        let held = chat.work.held.as_ref() == Some(&turn.message_id);
        let outcome = activity::outcome(turn, turn.took.or_else(|| self.took(chat, turn)));
        if let Some(outcome) = outcome.filter(|_| !held) {
            let key = key(turn, None);
            let open = chat.work.open.contains(&key);
            if !open {
                entries = entries.drain(activity::last_text(&entries)).collect();
            }
            let p = self.palette;
            let glyph = if open { Icon::ChevronDown } else { Icon::ChevronRight };
            let glyph = icon(glyph, 14.0, p.muted_foreground);
            let label = text(outcome).color(p.muted_foreground);
            reply = reply.push(self.line(glyph, label, String::new(), key));
        }
        let entries = entries.into_iter().map(|entry| match entry {
            Entry::Text { item, text: source } => {
                let content = match chat.work.texts.get(&key(turn, Some(item))) {
                    Some(parsed) => self.prose_view(chat, message, item, &parsed.items),
                    // It is parsed in a moment, and its words arrive then.
                    None if turn.is_running() => space().into(),
                    None => text(source).size(14).into(),
                };
                container(content).id(format!("text-{item}")).into()
            }
            Entry::Note(note) => {
                let note = text(note).size(12);
                note.color(self.palette.muted_foreground).into()
            }
            Entry::Row(row) => self.row_view(chat, message, turn, row),
        });
        reply = reply.extend(entries);
        let changed = activity::changed(turn, folder);
        if !held && !changed.is_empty() {
            reply = reply.push(self.changed_view(changed));
        }
        reply.into()
    }

    /// Under the reply, folded or not: what it did will not all be there after a restart.
    pub(crate) fn not_saved_view<'a>(&self, reason: &str) -> Element<'a, Message> {
        let notice = format!("This turn's activity could not be saved: {reason}");
        text(notice).size(12).color(self.palette.failed).into()
    }

    /// The files that a turn changed.
    fn changed_view<'a>(&'a self, files: Vec<String>) -> Element<'a, Message> {
        let p = self.palette;
        let head = row![
            icon(Icon::Change, 14.0, p.muted_foreground),
            text(activity::changed_label(files.len())).size(13)
        ]
        .spacing(8)
        .align_y(Center);
        let files = files.into_iter().map(|file| {
            let file = text(file).size(12).font(font::Font::MONOSPACE);
            file.wrapping(text::Wrapping::WordOrGlyph).into()
        });
        let content = column![head, self.detail_box(column(files).spacing(4))].spacing(6);
        container(content).id("changed").into()
    }

    /// A line that opens and folds `key`. `note` is always whole; `label` is cut if it is long.
    fn line<'a>(
        &self,
        glyph: Element<'a, Message>,
        label: iced::widget::Text<'a>,
        note: String,
        key: Key,
    ) -> Element<'a, Message> {
        let label = label.size(13).wrapping(text::Wrapping::None);
        let label = if note.is_empty() {
            label.into()
        } else {
            let note = text(note).size(13).wrapping(text::Wrapping::None);
            tail(label, note, 4.0)
        };
        button(row![glyph, label].spacing(8).align_y(Center))
            .padding([2, 0])
            .width(Fill)
            .clip(true)
            .style(styles::ghost(self.palette))
            .on_press(Message::Activity(Event::Toggle(key)))
            .into()
    }

    /// One row; open, with its actions below it.
    fn row_view<'a>(
        &'a self,
        chat: &'a Chat,
        message: usize,
        turn: &'a TurnSnapshot,
        row: Row,
    ) -> Element<'a, Message> {
        let p = self.palette;
        let glyph = match row.kind {
            Kind::Command => Icon::Command,
            Kind::Read => Icon::Read,
            Kind::Change => Icon::Change,
            Kind::Tool | Kind::Other => Icon::Tool,
            Kind::Subagent => Icon::Subagent,
            Kind::Tasks => Icon::Tasks,
            Kind::Question => Icon::Question,
        };
        let color = match row.state {
            State::Failed => p.failed,
            State::Running => p.working,
            State::Done | State::Declined | State::Stopped | State::Interrupted => {
                p.muted_foreground
            }
        };
        let key = key(turn, Some(row.item));
        let details = chat
            .work
            .open
            .contains(&key)
            .then(|| activity::details(turn, &row));
        let line = self.line(icon(glyph, 14.0, color), text(row.label), row.note, key);
        let Some(details) = details else {
            return line;
        };
        let details = details
            .into_iter()
            .map(|detail| self.detail_view(chat, message, row.kind, detail));
        column![line, self.detail_box(column(details).spacing(12))]
            .spacing(6)
            .into()
    }

    /// What an open row shows, at most [`DETAIL_HEIGHT`] high.
    fn detail_box<'a>(&self, content: impl Into<Element<'a, Message>>) -> Element<'a, Message> {
        let p = self.palette;
        let content = container(content).padding([8, 12]).width(Fill);
        container(scrollable(content).style(styles::scrollbar(p)).width(Fill))
            .id("detail")
            .max_height(DETAIL_HEIGHT)
            .width(Fill)
            .style(styles::code_block(p))
            .into()
    }

    /// An action: its command or path, whole, and its output. Or a task and its state.
    fn detail_view<'a>(
        &'a self,
        chat: &Chat,
        message: usize,
        kind: Kind,
        detail: Detail<'a>,
    ) -> Element<'a, Message> {
        let p = self.palette;
        let mono = |content: &'a str| text(content).size(12).font(font::Font::MONOSPACE);
        let title = mono(detail.title).color(if detail.state == State::Failed {
            p.failed
        } else {
            p.foreground
        });
        if kind == Kind::Tasks {
            let state = text(detail.output.unwrap_or_default()).size(12);
            return row![
                container(title).width(Fill),
                state.color(p.muted_foreground)
            ]
            .spacing(8)
            .into();
        }
        let mut head = row![container(title).width(Fill)].spacing(8);
        if detail.approved {
            let approved = text(activity::APPROVED).size(12);
            head = head.push(approved.color(p.muted_foreground));
        }
        let copies = |output: &&str| kind == Kind::Command && *output != activity::OUTPUT_NOT_SAVED;
        if let Some(output) = detail.output.filter(copies) {
            let item = detail.item;
            head = head.push(copy_button(
                p,
                CopyKey::Output { message, item },
                self.reading_of(chat).copied(),
                move || output.to_owned(),
            ));
        }
        let output = mono(detail.output.unwrap_or(NO_OUTPUT)).color(p.muted_foreground);
        column![
            head,
            container(output)
                .padding(Padding::ZERO.right(8))
                .width(Fill)
        ]
        .spacing(4)
        .into()
    }
}
