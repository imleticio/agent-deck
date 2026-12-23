//! Renaming the open thread in the top bar (HU #36 CA6).

use std::collections::{HashMap, HashSet};

use iced::keyboard::{self, key};
use iced::widget::{button, container, operation, row, text, text_input};
use iced::{Center, Element, Task};
use talo_core::Core;

use crate::field_keys::field_keys;
use crate::{App, Message, Screen, Sidebar, styles};

pub const RENAME: &str = "Rename";
pub const EMPTY: &str = "The title cannot be empty.";

/// The id of the title's field.
pub const FIELD: &str = "thread-title";

#[derive(Debug, Clone)]
pub enum Event {
    /// `Rename`: the title becomes a field.
    Start,
    Edit(String),
    /// Enter in the field.
    Save,
    /// Esc.
    Cancel,
    /// The new title was stored, or why it was not.
    Saved {
        conversation_id: String,
        result: Result<String, String>,
    },
}

#[derive(Debug)]
struct Field {
    id: String,
    text: String,
    error: Option<String>,
}

#[derive(Debug, Default)]
pub(crate) struct Renaming {
    /// The field, while the open thread is being renamed.
    field: Option<Field>,
    /// The threads whose new title is being stored.
    storing: HashSet<String>,
    /// The new titles: a list loaded later could have been read before they were stored.
    titles: HashMap<String, String>,
}

impl Renaming {
    pub(crate) fn is_storing(&self) -> bool {
        !self.storing.is_empty()
    }

    pub(crate) fn forget(&mut self, id: &str) {
        self.field.take_if(|field| field.id == id);
        self.storing.remove(id);
        self.titles.remove(id);
    }

    /// Puts the new titles in a list just loaded.
    pub(crate) fn apply(&self, sidebar: &mut Sidebar) {
        for conversation in sidebar.conversations_mut() {
            if let Some(title) = self.titles.get(&conversation.id) {
                conversation.title.clone_from(title);
            }
        }
    }
}

/// Esc in the title's field, which keeps it for itself; one that no widget took is
/// [`Message::Escape`].
pub fn title_key(
    event: iced::Event,
    status: iced::event::Status,
    _window: iced::window::Id,
) -> Option<Message> {
    let escape = matches!(
        event,
        iced::Event::Keyboard(keyboard::Event::KeyPressed {
            key: keyboard::Key::Named(key::Named::Escape),
            ..
        })
    );
    (escape && status == iced::event::Status::Captured).then_some(Message::Rename(Event::Cancel))
}

impl App {
    /// The text of the title's field, while the open thread is being renamed.
    pub fn title_field(&self) -> Option<&str> {
        self.renaming.field.as_ref().map(|field| field.text.as_str())
    }

    /// Why the title in the field was not saved.
    pub fn title_error(&self) -> Option<&str> {
        self.renaming.field.as_ref()?.error.as_deref()
    }

    pub(crate) fn rename(&mut self, event: Event) -> Task<Message> {
        match event {
            Event::Start => {
                let Some(conversation) = self.chat.as_ref().map(|chat| &chat.conversation) else {
                    return Task::none();
                };
                if self.renaming.storing.contains(&conversation.id) {
                    return Task::none();
                }
                self.renaming.field = Some(Field {
                    id: conversation.id.clone(),
                    text: conversation.title.clone(),
                    error: None,
                });
                for session in self.terminals.values_mut() {
                    session.set_focused(false);
                }
                return Task::batch([operation::focus(FIELD), operation::select_all(FIELD)]);
            }
            Event::Edit(text) => {
                if let Some(field) = &mut self.renaming.field {
                    field.text = text;
                    field.error = None;
                }
            }
            Event::Save => {
                let (Some(core), Some(field)) = (self.core.clone(), &mut self.renaming.field)
                else {
                    return Task::none();
                };
                let title = field.text.trim().to_owned();
                if title.is_empty() {
                    field.error = Some(EMPTY.to_owned());
                } else if self.renaming.storing.insert(field.id.clone()) {
                    return Task::perform(store(core, field.id.clone(), title), |event| {
                        Message::Rename(event)
                    });
                }
            }
            Event::Cancel => {
                // Once Enter was pressed there is no way back.
                let storing = &self.renaming.storing;
                self.renaming.field.take_if(|field| !storing.contains(&field.id));
            }
            Event::Saved {
                conversation_id,
                result,
            } => {
                self.renaming.storing.remove(&conversation_id);
                self.renamed(&conversation_id, result);
                if self.closing {
                    return self.request_close();
                }
            }
        }
        Task::none()
    }

    fn renamed(&mut self, id: &str, result: Result<String, String>) {
        match result {
            Ok(title) => {
                self.renaming.field.take_if(|field| field.id == id);
                if let Some(chat) = self.chat_mut(id) {
                    chat.conversation.title.clone_from(&title);
                }
                self.renaming.titles.insert(id.to_owned(), title);
                self.renaming.apply(&mut self.sidebar);
            }
            Err(error) => {
                let error = format!("Could not rename the thread: {error}");
                match &mut self.renaming.field {
                    Some(field) if field.id == id => field.error = Some(error),
                    _ => self.notice = Some(error),
                }
            }
        }
    }

    /// The field belongs to the thread on screen: it goes with it, without saving.
    pub(crate) fn leave_title(&mut self) {
        let shown = self.selected().filter(|_| self.screen == Screen::Chat);
        let left = |field: &Field| Some(field.id.as_str()) != shown;
        if self.renaming.field.as_ref().is_some_and(left) {
            self.renaming.field = None;
        }
    }

    /// The field in place of the title, and why its text was not saved.
    pub(crate) fn title_view(&self) -> Option<Element<'_, Message>> {
        let p = self.palette;
        let field = self.renaming.field.as_ref()?;
        let input = text_input("", &field.text)
            .id(FIELD)
            .size(14)
            .padding([4, 8])
            .width(320)
            .style(styles::title_field(p))
            .on_input(|text| Message::Rename(Event::Edit(text)))
            .on_submit(Message::Rename(Event::Save));
        let mut view = row![field_keys(input)].spacing(12).align_y(Center);
        if let Some(error) = &field.error {
            view = view.push(text(error).size(12).color(p.destructive));
        }
        Some(view.into())
    }

    /// The buttons of the open thread, at the right end of the top bar.
    pub(crate) fn thread_actions(&self) -> Element<'_, Message> {
        let p = self.palette;
        let rename = button(text(RENAME).size(12))
            .padding([4, 8])
            .style(styles::ghost(p))
            .on_press(Message::Rename(Event::Start));
        container(row![rename, self.delete_button()].spacing(4)).id("thread-actions").into()
    }
}

async fn store(core: Core, conversation_id: String, title: String) -> Event {
    let result = core.rename_conversation(conversation_id.clone(), title).await;
    Event::Saved {
        conversation_id,
        result: result
            .map(|conversation| conversation.title)
            .map_err(|error| error.to_string()),
    }
}
