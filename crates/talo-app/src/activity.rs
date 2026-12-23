//! What the agent does, among the texts of its reply (HU #30). What each row says comes from
//! `talo_core::services::activity`; here it is drawn, opened and folded.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use iced::widget::{button, column, container, markdown, row, scrollable, text};
use iced::{Center, Element, Fill, Padding, font};
use talo_core::services::activity::{self, Detail, Entry, Kind, Row, State};
use talo_core::services::turns::{TurnItem, TurnSnapshot};

use crate::icons::{Icon, icon};
use crate::reading::{CopyKey, copy_button};
use crate::{App, Chat, Message, Parsed, styles};

/// The most an open row takes; then it scrolls.
pub const DETAIL_HEIGHT: f32 = 288.0;

pub const NO_OUTPUT: &str = "No output";

/// Something of a turn: the place where it starts among the turn's items.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Key {
    /// The id of the reply.
    turn: String,
    item: usize,
}

#[derive(Debug, Clone)]
pub enum Event {
    /// A click on a row: opens or folds it.
    Toggle(Key),
}

/// The turns of a thread, as the numbered events and the history tell them.
#[derive(Debug, Clone, Default)]
pub(crate) struct Work {
    turns: Vec<TurnSnapshot>,
    /// The open rows.
    open: HashSet<Key>,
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

    /// The turn of reply `id` if it has anything else than text.
    pub(crate) fn rows_of(&self, id: &str) -> Option<&TurnSnapshot> {
        let turn = self.turns.iter().find(|turn| turn.message_id == id)?;
        has_rows(turn).then_some(turn)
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

fn has_rows(turn: &TurnSnapshot) -> bool {
    turn.items
        .iter()
        .any(|item| matches!(item, TurnItem::Event(_)))
}

/// Text only grows, so one with the length of its parse has not changed.
fn parse_texts(turn: &TurnSnapshot, texts: &mut HashMap<Key, Parsed>) {
    if !has_rows(turn) {
        return;
    }
    for entry in activity::entries(turn, None) {
        let Entry::Text { item, text } = entry else {
            continue;
        };
        let key = key(turn, item);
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

fn key(turn: &TurnSnapshot, item: usize) -> Key {
    Key {
        turn: turn.message_id.clone(),
        item,
    }
}

impl App {
    pub(crate) fn work(&mut self, event: Event) {
        let Event::Toggle(key) = event;
        let Some(chat) = &mut self.chat else {
            return;
        };
        let open = &mut chat.work.open;
        if !open.remove(&key) {
            open.insert(key);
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
        activity::entries(turn, self.folder(chat).as_deref())
            .into_iter()
            .filter_map(|entry| match entry {
                Entry::Text { .. } => None,
                Entry::Note(note) => Some(note),
                Entry::Row(row) => Some(row.label),
            })
            .collect()
    }

    /// Where the agent of `chat` runs: its repo, or the folder talo-core gives to the threads
    /// without one.
    fn folder(&self, chat: &Chat) -> Option<PathBuf> {
        match &chat.conversation.repository_path {
            Some(path) => Some(path.into()),
            None => Some(self.core.as_ref()?.data_dir().join("scratch")),
        }
    }

    /// The reply of `turn`, message `message` of `chat`: its texts with the rows between them.
    pub(crate) fn work_view<'a>(
        &'a self,
        chat: &'a Chat,
        message: usize,
        turn: &'a TurnSnapshot,
    ) -> Element<'a, Message> {
        let p = self.palette;
        let entries = activity::entries(turn, self.folder(chat).as_deref());
        column(entries.into_iter().map(|entry| match entry {
            Entry::Text { item, text: source } => {
                let content = match chat.work.texts.get(&key(turn, item)) {
                    Some(parsed) => self.prose_view(message, item, &parsed.items),
                    None => text(source).size(14).into(),
                };
                container(content).id(format!("text-{item}")).into()
            }
            Entry::Note(note) => text(note).size(12).color(p.muted_foreground).into(),
            Entry::Row(row) => self.row_view(chat, message, turn, row),
        }))
        .spacing(10)
        .width(Fill)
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
            Kind::Tool => Icon::Tool,
        };
        let color = match row.state {
            State::Failed => p.failed,
            State::Running => p.working,
            State::Done | State::Stopped => p.muted_foreground,
        };
        let key = key(turn, row.item);
        let details = chat
            .work
            .open
            .contains(&key)
            .then(|| activity::details(turn, &row));
        let line = button(
            row![
                icon(glyph, 14.0, color),
                text(row.label).size(13).wrapping(text::Wrapping::None)
            ]
            .spacing(8)
            .align_y(Center),
        )
        .padding([2, 0])
        .width(Fill)
        .clip(true)
        .style(styles::ghost(p))
        .on_press(Message::Activity(Event::Toggle(key)));
        let Some(details) = details else {
            return line.into();
        };
        let details = details
            .into_iter()
            .map(|detail| self.detail_view(message, row.kind, detail));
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

    /// An action: its command or path, whole, and its output.
    fn detail_view<'a>(
        &'a self,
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
        let mut head = row![container(title).width(Fill)].spacing(8);
        if let Some(output) = detail.output.filter(|_| kind == Kind::Command) {
            let item = detail.item;
            head = head.push(copy_button(
                p,
                CopyKey::Output { message, item },
                self.reading.copied(),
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
