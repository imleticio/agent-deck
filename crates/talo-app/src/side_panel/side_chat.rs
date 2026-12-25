//! A second conversation beside the thread (S10). It starts from everything said in the thread and
//! changes nothing in it: it has its own agent session, a copy of the thread's, which asks before it
//! changes a file. It lasts what its tab does, also while other threads are open; talo-core deletes at
//! the next start those that were left.
//!
//! Its messages are those of the main one, drawn and followed by the same functions; what they say when
//! something is pressed is sent here instead ([`beside`]).

use std::collections::{HashMap, HashSet};

use iced::widget::text_editor::{self, Motion};
use iced::widget::{button, column, container, markdown, operation, row, text};
use iced::{Center, Element, Fill, Padding, Task};
use talo_core::models::{Conversation, MessageRole};

use super::{At, Kind, TabId};
use crate::attachments::Outgoing;
use crate::icons::{Icon, icon};
use crate::reading::Reading;
use crate::{
    App, Chat, ComposerAction, FIELD, Field, Message, activity, banner_view, centered, motion,
    paste_dialog, reading, styles,
};

/// What its empty message field shows.
pub const ASK: &str = "Ask about this thread";
/// Before its first message.
pub const EMPTY: &str = "Knows this thread. Changes nothing in it.";
/// Under a reply: puts it in the message field of the thread.
pub const GIVE: &str = "Send to the thread";

/// The id of its message field.
pub const SIDE_FIELD: &str = "side-message-field";

/// Something in the tab `tab`.
#[derive(Debug, Clone)]
pub struct Event {
    pub tab: TabId,
    pub action: Action,
}

#[derive(Debug, Clone)]
pub enum Action {
    /// In its message field.
    Edit(text_editor::Action),
    /// Enter, or its send button.
    Send,
    /// Its stop button.
    Stop,
    /// Esc in its message field.
    Escape,
    /// Its first send created it (or failed to).
    Created(Result<Box<Conversation>, String>),
    Reading(reading::Event),
    Activity(activity::Event),
    Link(markdown::Uri),
    /// [`GIVE`], of a reply with this text.
    Give(String),
}

/// The conversation of a tab.
struct SideChat {
    thread: String,
    /// `None` until its first message.
    chat: Option<Chat>,
    composer: text_editor::Content,
    /// Its first message, while it is created.
    creating: Option<String>,
    /// Why it could not be.
    error: Option<String>,
    reading: Reading,
}

#[derive(Default)]
pub(crate) struct SideChats {
    open: HashMap<TabId, SideChat>,
    /// Every one there was since the app started: what is said late about them is of no thread.
    ids: HashSet<String>,
    /// Those whose tab was closed, to be stopped and deleted.
    ended: Vec<String>,
}

impl SideChats {
    pub(crate) fn chats(&self) -> impl Iterator<Item = &Chat> {
        self.open.values().filter_map(|side| side.chat.as_ref())
    }

    fn get(&self, id: &str) -> Option<(TabId, &SideChat)> {
        let mut open = self.open.iter();
        let (tab, side) = open.find(|(_, side)| side.chat.as_ref().is_some_and(|chat| chat.conversation.id == id))?;
        Some((*tab, side))
    }

    fn get_mut(&mut self, id: &str) -> Option<&mut SideChat> {
        let (tab, _) = self.get(id)?;
        self.open.get_mut(&tab)
    }

    pub(crate) fn tab_of(&self, id: &str) -> Option<TabId> {
        self.get(id).map(|(tab, _)| tab)
    }

    pub(crate) fn chat_mut(&mut self, id: &str) -> Option<&mut Chat> {
        self.get_mut(id)?.chat.as_mut()
    }

    pub(crate) fn reading_mut(&mut self, id: &str) -> Option<&mut Reading> {
        Some(&mut self.get_mut(id)?.reading)
    }

    pub(crate) fn composer_of(&mut self, id: &str) -> Option<&mut text_editor::Content> {
        Some(&mut self.get_mut(id)?.composer)
    }

    /// The first message of one beside `thread` is on its way.
    pub(crate) fn is_creating_for(&self, thread: &str) -> bool {
        self.open.values().any(|side| side.creating.is_some() && side.thread == thread)
    }

    /// How many have a first message on its way.
    pub(crate) fn creating(&self) -> usize {
        self.open.values().filter(|side| side.creating.is_some()).count()
    }
}

/// `message` of the view of `tab`: what the main one takes as its own is for this one.
fn beside(tab: TabId, message: Message) -> Message {
    let action = match message {
        Message::Edit(action) => Action::Edit(action),
        Message::Send => Action::Send,
        Message::Stop => Action::Stop,
        Message::Escape => Action::Escape,
        Message::Reading(event) => Action::Reading(event),
        Message::Activity(event) => Action::Activity(event),
        Message::Link(link) => Action::Link(link),
        other => return other,
    };
    Message::SideChat(Event { tab, action })
}

impl App {
    pub(crate) fn side_chat_event(&mut self, event: Event) -> Task<Message> {
        let Event { tab, action } = event;
        if let Action::Created(result) = action {
            return self.side_created(tab, result);
        }
        let shown = self.shown_side_tab() == Some(tab);
        let Some(side) = self.side.side_chat.open.get_mut(&tab) else {
            return Task::none();
        };
        let id = side.chat.as_ref().map(|chat| chat.conversation.id.clone());
        let of_tab = move |event| Message::SideChat(Event { tab, action: Action::Reading(event) });
        match action {
            Action::Created(_) => {}
            Action::Edit(action) => side.composer.perform(action),
            Action::Send => return self.side_send(tab),
            Action::Stop => {
                if let Some(id) = id {
                    return self.stop(&id);
                }
            }
            Action::Escape => {
                if self.has_dialog() || self.choices.is_open() || self.projects.is_open() {
                    return self.handle(Message::Escape);
                }
                let cancel = self.shown_terminals().find_map(paste_dialog::cancel);
                if let Some(cancel) = cancel {
                    return self.handle(cancel);
                }
                return self.escape_beside(tab);
            }
            Action::Reading(event) => return side.reading.read(event).map(of_tab),
            Action::Activity(event) => {
                if let Some(chat) = &mut side.chat {
                    return chat.toggle(event, &mut side.reading);
                }
            }
            Action::Link(link) => {
                side.reading.set_opener(&self.reading);
                return side.reading.open_link(id.unwrap_or_default(), &link).map(of_tab);
            }
            Action::Give(text) if shown => return self.give(&text),
            Action::Give(_) => {}
        }
        Task::none()
    }

    fn side_send(&mut self, tab: TabId) -> Task<Message> {
        if !self.side_can_send(tab) || !self.side_has_text(tab) {
            return Task::none();
        }
        let (Some(core), Some(side)) = (self.core.clone(), self.side.side_chat.open.get_mut(&tab))
        else {
            return Task::none();
        };
        let content = std::mem::take(&mut side.composer).text().trim().to_owned();
        side.error = None;
        if let Some(chat) = &side.chat {
            let id = chat.conversation.id.clone();
            return self.run_in(&id, Outgoing::text(content));
        }
        side.creating = Some(content);
        let thread = side.thread.clone();
        Task::perform(
            async move {
                let created = core.create_side_conversation(thread).await;
                created.map(Box::new).map_err(|error| error.to_string())
            },
            move |result| Message::SideChat(Event { tab, action: Action::Created(result) }),
        )
    }

    fn side_created(
        &mut self,
        tab: TabId,
        result: Result<Box<Conversation>, String>,
    ) -> Task<Message> {
        let sides = &mut self.side.side_chat;
        if let Ok(conversation) = &result {
            sides.ids.insert(conversation.id.clone());
        }
        let Some(side) = sides.open.get_mut(&tab) else {
            // Its tab was closed meanwhile.
            sides.ended.extend(result.ok().map(|conversation| conversation.id));
            return Task::none();
        };
        let content = side.creating.take().unwrap_or_default();
        match result {
            Ok(mut conversation) => {
                // The model just chosen may not be stored yet.
                let open = self.chat.as_ref().map(|chat| &chat.conversation);
                if let Some(thread) = open.filter(|thread| thread.id == side.thread) {
                    conversation.model.clone_from(&thread.model);
                }
                let id = conversation.id.clone();
                side.chat = Some(Chat::new(*conversation));
                self.run_in(&id, Outgoing::text(content))
            }
            Err(error) => {
                side.error = Some(format!("Could not start it: {error}"));
                if side.composer.text().trim().is_empty() {
                    side.composer = text_editor::Content::with_text(&content);
                }
                self.agent_ended(true)
            }
        }
    }

    /// Adds `text` to the message field of the thread, which gets the keyboard; nothing is sent.
    fn give(&mut self, text: &str) -> Task<Message> {
        let typed = self.composer.text();
        let text = match typed.trim_end() {
            "" => text.trim().to_owned(),
            typed => format!("{typed}\n\n{}", text.trim()),
        };
        self.composer = text_editor::Content::with_text(&text);
        self.composer.perform(text_editor::Action::Move(Motion::DocumentEnd));
        self.side.beside = false;
        self.uncover_chat();
        operation::focus(FIELD)
    }

    /// Stops the reply of `tab`; as in the main one, not with something written.
    fn escape_beside(&self, tab: TabId) -> Task<Message> {
        let side = self.side.side_chat.open.get(&tab).filter(|_| !self.side_has_text(tab));
        let chat = side.and_then(|side| side.chat.as_ref());
        chat.map_or_else(Task::none, |chat| self.stop(&chat.conversation.id))
    }

    /// Esc when no field took it, if it is for the conversation beside the thread: it was used last, or
    /// the thread is under it.
    pub(crate) fn side_escape(&self) -> Option<Task<Message>> {
        let tab = self.shown_side_tab()?;
        (self.side.beside || self.covers_chat()).then(|| self.escape_beside(tab))
    }

    /// Keeps which of the two conversations is being used.
    pub(crate) fn follow_use(&mut self, message: &Message) {
        match message {
            Message::SideChat(event) => match event.action {
                Action::Created(_) | Action::Reading(_) => {}
                _ => self.side.beside = true,
            },
            Message::Respond { conversation_id, .. } => {
                self.side.beside = self.is_side(conversation_id);
            }
            Message::Edit(_) | Message::Send | Message::Activity(_) | Message::Link(_) => {
                self.side.beside = false;
            }
            _ => {}
        }
    }

    pub(super) fn side_chat_shown(&mut self, at: &At) -> Task<Message> {
        let Some(thread) = at.thread.clone() else {
            return Task::none();
        };
        let side = self.side.side_chat.open.entry(at.tab).or_insert_with(|| SideChat {
            thread,
            chat: None,
            composer: text_editor::Content::new(),
            creating: None,
            error: None,
            reading: Reading::beside(),
        });
        // Its last text was not parsed while it was not on screen.
        if let Some(chat) = side.chat.as_mut().filter(|chat| chat.pending() > 0) {
            chat.parse_last();
        }
        Task::none()
    }

    pub(super) fn side_chat_closed(&mut self, tab: TabId) {
        let sides = &mut self.side.side_chat;
        if let Some(chat) = sides.open.remove(&tab).and_then(|side| side.chat) {
            sides.ended.push(chat.conversation.id);
        }
    }

    pub(super) fn side_chat_title(&self, _tab: TabId) -> Option<String> {
        None
    }

    /// There is an agent session to start from, of an agent that can copy it.
    pub(super) fn can_open_side_chat(&self) -> bool {
        let (Some(core), Some(chat)) = (&self.core, &self.chat) else {
            return false;
        };
        let agent = chat.conversation.agent_id.as_deref();
        // The list may be from before its first message.
        let replied = |chat: &Chat| {
            let mut messages = chat.messages.iter();
            messages.any(|message| matches!(message.role, MessageRole::Assistant) && !message.id.is_empty())
        };
        core.agents().forks(agent) && (agent.is_some() || replied(chat))
    }

    /// Gives the keyboard to its message field, if it is what the panel shows.
    pub(super) fn focus_side_chat(&mut self) -> Option<Task<Message>> {
        self.side.beside = self.shown_side_tab().is_some();
        self.side.beside.then(|| operation::focus(SIDE_FIELD))
    }

    fn shown_side_tab(&self) -> Option<TabId> {
        self.side_tab().filter(|(_, kind)| *kind == Kind::SideChat).map(|(tab, _)| tab)
    }

    /// The conversation beside the thread, if it is on screen and has begun.
    pub fn side_chat(&self) -> Option<&Chat> {
        self.side.side_chat.open.get(&self.shown_side_tab()?)?.chat.as_ref()
    }

    /// The text of its message field.
    pub fn side_chat_text(&self) -> Option<String> {
        let side = self.side.side_chat.open.get(&self.shown_side_tab()?)?;
        Some(side.composer.text())
    }

    pub(crate) fn shown_side_mut(&mut self) -> Option<&mut Chat> {
        let tab = self.shown_side_tab()?;
        self.side.side_chat.open.get_mut(&tab)?.chat.as_mut()
    }

    /// Whether `id` is on screen beside the thread.
    pub(crate) fn shows_side(&self, id: &str) -> bool {
        self.side_chat().is_some_and(|chat| chat.conversation.id == id)
    }

    /// Whether `id` is, or was, a conversation beside a thread.
    pub(crate) fn is_side(&self, id: &str) -> bool {
        self.side.side_chat.ids.contains(id)
    }

    /// How `chat` is being read.
    pub(crate) fn reading_of(&self, chat: &Chat) -> &Reading {
        let side = self.side.side_chat.get(&chat.conversation.id);
        side.map_or(&self.reading, |(_, side)| &side.reading)
    }

    /// Where it is in the window: when it changes, iced builds its scrollable again, at the start.
    pub(crate) fn side_chat_place(&self) -> Option<(TabId, bool)> {
        Some((self.shown_side_tab()?, self.sidebar_width().is_some()))
    }

    pub(crate) fn restore_side_chat(&mut self) -> Task<Message> {
        let side = self.shown_side_tab().and_then(|tab| self.side.side_chat.open.get_mut(&tab));
        side.map_or_else(Task::none, |side| side.reading.restore())
    }

    /// As the main one, a turn that is being read does not fold when it ends.
    pub(crate) fn hold_side_chats(&mut self) {
        for side in self.side.side_chat.open.values_mut() {
            if let Some(chat) = &mut side.chat {
                chat.work.hold(side.reading.following());
            }
        }
    }

    /// Stops and deletes those whose tab was closed.
    pub(crate) fn end_side_chats(&mut self) -> Option<Task<Message>> {
        let ended = std::mem::take(&mut self.side.side_chat.ended);
        let core = self.core.clone().filter(|_| !ended.is_empty())?;
        let end = async move {
            for id in ended {
                // The next start deletes it.
                if let Err(error) = core.end_side_conversation(id).await {
                    eprintln!("Could not end a side conversation: {error}");
                }
            }
        };
        Some(Task::future(end).discard())
    }

    fn side_has_text(&self, tab: TabId) -> bool {
        let side = self.side.side_chat.open.get(&tab);
        side.is_some_and(|side| !side.composer.text().trim().is_empty())
    }

    fn side_can_send(&self, tab: TabId) -> bool {
        let Some(side) = self.side.side_chat.open.get(&tab) else {
            return false;
        };
        let ready = |chat: &Chat| {
            let id = &chat.conversation.id;
            !self.running.contains_key(id) && !self.loading.contains_key(id)
        };
        self.core.is_some()
            && self.close.is_none()
            && self.agent_error.is_none()
            && !self.is_switching()
            && side.creating.is_none()
            && side.chat.as_ref().is_none_or(ready)
    }

    /// [`GIVE`] under a reply of `id`, if it is a conversation beside a thread.
    pub(crate) fn give_button<'a>(&self, id: &str, reply: &'a str) -> Option<Element<'a, Message>> {
        let tab = self.side.side_chat.tab_of(id)?;
        let p = self.palette;
        let label = row![icon(Icon::ArrowLeft, 12.0, p.muted_foreground), text(GIVE).size(11)];
        let give = button(label.spacing(4).align_y(Center))
            .padding([2, 4])
            .style(styles::ghost(p))
            .on_press_with(move || Message::SideChat(Event { tab, action: Action::Give(reply.to_owned()) }));
        Some(container(give).id("give").into())
    }

    pub(super) fn side_chat_view(&self, at: &At) -> Element<'_, Message> {
        let p = self.palette;
        let tab = at.tab;
        let Some(side) = self.side.side_chat.open.get(&tab) else {
            return column![].into();
        };
        let messages: Element<'_, Message> = match &side.chat {
            Some(chat) => {
                let lines = chat.messages.iter().enumerate();
                let lines = lines.map(|(index, message)| self.message_view(chat, index, message));
                let padding = Padding { top: 12.0, bottom: 24.0, ..Padding::ZERO };
                let messages = container(column(lines).spacing(24)).id("side-messages").padding(padding);
                let sent = chat.sent_at().filter(|_| self.moves());
                self.scroll_view(&side.reading, motion::glide(centered(messages), motion::Way::Scroll(sent)))
            }
            None => {
                let empty = column![
                    icon(Icon::SideChat, 20.0, p.muted_foreground),
                    text(EMPTY).size(13).color(p.muted_foreground).align_x(Center)
                ];
                container(empty.spacing(10).align_x(Center)).center(Fill).into()
            }
        };
        let chat = side.chat.as_ref();
        let errors = [&side.error, &self.agent_error].into_iter().filter_map(|error| error.as_deref());
        let errors = errors
            .chain(chat.and_then(|chat| chat.error.as_deref()))
            .chain(side.reading.link_error());
        let mut bottom = column(errors.map(|error| banner_view(p, error))).spacing(12);
        if let Some(chat) = chat {
            bottom = bottom.extend(self.working_view(&chat.conversation.id));
            bottom = bottom.extend(self.request_view(chat));
        }
        let runs = chat.is_some_and(|chat| self.running.contains_key(&chat.conversation.id));
        let action = if runs {
            ComposerAction::Stop
        } else {
            ComposerAction::Send { enabled: self.side_can_send(tab) && self.side_has_text(tab) }
        };
        bottom = bottom.push(self.field_view(Field {
            content: &side.composer,
            ids: [SIDE_FIELD, "side-composer", "side-composer-field", "side-composer-action"],
            placeholder: ASK,
            lines: 1.0,
            haze: false,
            enabled: self.core.is_some() && self.agent_error.is_none(),
            action,
            creating: side.creating.is_some(),
            sent: chat.and_then(Chat::sent_at),
            attaches: false,
            above: None,
            controls: [None, None],
        }));
        let view = column![messages, centered(bottom)].spacing(12);
        let view = container(view).padding(Padding { top: 0.0, right: 16.0, bottom: 16.0, left: 16.0 });
        Element::from(view.width(Fill).height(Fill)).map(move |message| beside(tab, message))
    }
}
