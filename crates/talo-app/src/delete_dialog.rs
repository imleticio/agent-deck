//! Deleting the open thread for good (HU #36 CA7 and CA8): the question, and forgetting all that the
//! app keeps of it.

use std::collections::HashSet;

use iced::widget::{button, column, container, row, space, text, tooltip};
use iced::{Element, Task};
use talo_core::Core;

use crate::{App, Message, Sidebar, TITLE_CHARS, organize, paste_dialog, rename, styles, truncate};

pub const DELETE: &str = "Delete";
pub const CANCEL: &str = "Cancel";
/// With a terminal open.
pub const TERMINAL: &str = "Its terminal will be closed.";
/// Why a thread that works or waits for an answer cannot be deleted.
pub const BLOCKED: &str = "Stop the agent before deleting this thread.";

/// `Delete "<title>"?`
pub fn title(thread: &str) -> String {
    format!("Delete \"{}\"?", truncate(thread, TITLE_CHARS))
}

/// What is deleted and what is not; `agent` is the thread's.
pub fn body(agent: &str) -> String {
    format!(
        "Its messages are deleted from Talo and cannot be recovered. Your files, branches \
         and {agent}'s own session stay on this Mac."
    )
}

#[derive(Debug, Clone)]
pub enum Event {
    /// `Delete` in the top bar.
    Ask,
    Cancel,
    /// `Delete` in the question.
    Confirm,
    /// It was deleted, or what to say instead.
    Deleted {
        conversation_id: String,
        result: Result<(), String>,
    },
}

#[derive(Debug)]
struct Question {
    id: String,
    title: String,
    agent: &'static str,
    /// It was answered: there is no way back.
    deleting: bool,
    /// Why it was not deleted.
    error: Option<String>,
}

#[derive(Debug, Default)]
pub(crate) struct Deletion {
    question: Option<Question>,
    /// The threads deleted since the app started. What is said about them late is ignored: their
    /// agent's last events, a load, or a list read before.
    deleted: HashSet<String>,
}

impl Deletion {
    pub(crate) fn has_dialog(&self) -> bool {
        self.question.is_some()
    }

    pub(crate) fn is_deleting(&self) -> bool {
        self.question.as_ref().is_some_and(|question| question.deleting)
    }

    /// Takes the deleted threads out of a list just loaded.
    pub(crate) fn apply(&self, sidebar: &mut Sidebar) {
        for entry in &mut sidebar.projects {
            entry.conversations.retain(|thread| !self.deleted.contains(&thread.id));
        }
        sidebar.unassigned.retain(|thread| !self.deleted.contains(&thread.id));
    }

    /// Whether `message` only says something of a deleted thread.
    pub(crate) fn ignores(&self, message: &Message) -> bool {
        let id = match message {
            Message::Agent(notification) => &notification.conversation_id,
            Message::MessagesLoaded {
                conversation_id, ..
            }
            | Message::Responded {
                conversation_id, ..
            }
            | Message::Finished {
                conversation_id, ..
            }
            | Message::Cancelled {
                conversation_id, ..
            }
            | Message::Rename(rename::Event::Saved {
                conversation_id, ..
            }) => conversation_id,
            Message::Open(id)
            | Message::Organize(
                organize::Event::Settle(id)
                | organize::Event::MoveToActive(id)
                | organize::Event::Pin(id)
                | organize::Event::Unpin(id),
            ) => id,
            _ => return false,
        };
        self.deleted.contains(id)
    }
}

impl App {
    /// The title of the question before deleting a thread, while it is asked.
    pub fn delete_question(&self) -> Option<String> {
        Some(title(&self.deletion.question.as_ref()?.title))
    }

    /// Why the thread was not deleted.
    pub fn delete_error(&self) -> Option<&str> {
        self.deletion.question.as_ref()?.error.as_deref()
    }

    /// Whether `Delete` is enabled for the open thread; if not, [`BLOCKED`] is its tooltip.
    pub fn can_delete(&self) -> bool {
        self.selected().is_some_and(|id| !self.is_pending(id))
    }

    pub(crate) fn delete(&mut self, event: Event) -> Task<Message> {
        match event {
            Event::Ask => {
                if !self.can_delete() || self.deletion.has_dialog() || self.close.is_some() {
                    return Task::none();
                }
                let (Some(core), Some(chat)) = (&self.core, &self.chat) else {
                    return Task::none();
                };
                let conversation = &chat.conversation;
                self.deletion.question = Some(Question {
                    id: conversation.id.clone(),
                    title: conversation.title.clone(),
                    agent: core.agents().name_of(conversation.agent_id.as_deref()),
                    deleting: false,
                    error: None,
                });
                return self.release_keyboard();
            }
            Event::Cancel => {
                self.deletion.question.take_if(|question| !question.deleting);
            }
            Event::Confirm => {
                let Some(id) = self.deletion.question.as_ref().map(|asked| asked.id.clone()) else {
                    return Task::none();
                };
                let pending = self.is_pending(&id);
                let (Some(core), Some(question)) =
                    (self.core.clone(), &mut self.deletion.question)
                else {
                    return Task::none();
                };
                if question.deleting {
                    return Task::none();
                }
                if pending {
                    question.error = Some(BLOCKED.to_owned());
                    return Task::none();
                }
                question.error = None;
                question.deleting = true;
                return Task::perform(delete(core, id), Message::Delete);
            }
            Event::Deleted {
                conversation_id,
                result: Ok(()),
            } => {
                self.deletion.question = None;
                return self.forget(&conversation_id);
            }
            Event::Deleted {
                result: Err(error), ..
            } => {
                if let Some(question) = &mut self.deletion.question {
                    question.deleting = false;
                    question.error = Some(error);
                }
                if self.closing {
                    return self.request_close();
                }
            }
        }
        Task::none()
    }

    /// Drops everything of a deleted thread, which ends its shell too. If it was open, an empty
    /// one takes its place.
    fn forget(&mut self, id: &str) -> Task<Message> {
        self.deletion.deleted.insert(id.to_owned());
        self.deletion.apply(&mut self.sidebar);
        self.background.remove(id);
        self.terminals.remove(id);
        self.forget_side(id);
        self.unsent.remove(&Some(id.to_owned()));
        self.attachments.forget(id);
        self.loading.remove(id);
        // talo-core refused a message that was on its way.
        let sending = self.running.remove(id).is_some();
        self.attention.forget(id);
        self.organized.forget(id);
        self.renaming.forget(id);
        self.choices.forget(id);
        let draft = if self.selected() == Some(id) {
            self.chat = None;
            self.composer = Default::default();
            self.attachments.show(&None);
            self.open_draft()
        } else {
            Task::none()
        };
        let close = if self.closing {
            self.request_close()
        } else if sending {
            self.agent_ended(false)
        } else {
            Task::none()
        };
        Task::batch([draft, close])
    }

    /// `Delete` in the top bar.
    pub(crate) fn delete_button(&self) -> Element<'_, Message> {
        let p = self.palette;
        let enabled = self.can_delete();
        let delete = button(text(DELETE).size(12))
            .padding([4, 8])
            .style(styles::ghost(p))
            .on_press_maybe(enabled.then_some(Message::Delete(Event::Ask)));
        if enabled {
            return delete.into();
        }
        let why = container(text(BLOCKED).size(12))
            .padding([6, 10])
            .style(styles::settings_card(p));
        tooltip(delete, why, tooltip::Position::Bottom).gap(8).into()
    }

    /// The question, while it is asked.
    pub(crate) fn delete_view(&self) -> Option<Element<'_, Message>> {
        let p = self.palette;
        let question = self.deletion.question.as_ref()?;
        let choice = |label, event| {
            button(text(label).size(13))
                .padding([6, 14])
                .on_press_maybe((!question.deleting).then_some(Message::Delete(event)))
        };
        let mut end = column![].spacing(12);
        let terminal = self.terminals.get(&question.id);
        if terminal.is_some_and(|session| !session.is_closed()) {
            end = end.push(text(TERMINAL).size(13).color(p.muted_foreground));
        }
        if let Some(error) = &question.error {
            end = end.push(text(error).size(13).color(p.destructive));
        }
        end = end.push(
            row![
                space::horizontal(),
                choice(CANCEL, Event::Cancel).style(styles::outline(p)),
                choice(DELETE, Event::Confirm).style(styles::danger(p)),
            ]
            .spacing(8),
        );
        let title = title(&question.title);
        Some(paste_dialog::card(p, title, body(question.agent), end.into()))
    }
}

async fn delete(core: Core, conversation_id: String) -> Event {
    let result = match core.delete_conversation(conversation_id.clone()).await {
        Err(error) if error.kind == "busy" => Err(BLOCKED.to_owned()),
        // It is gone already.
        Err(error) if error.kind != "not_found" => {
            Err(format!("Could not delete the thread: {error}"))
        }
        _ => Ok(()),
    };
    Event::Deleted {
        conversation_id,
        result,
    }
}
