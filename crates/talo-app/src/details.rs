//! The card with the details of the thread, over the chat: this computer, its folder, the editors, the
//! scripts of its project, its branch and what changed.

use iced::widget::space;
use iced::{Element, Task};

use crate::{App, Message};

#[derive(Debug, Clone)]
pub enum Event {
    /// The button of the bar.
    Toggle,
}

#[derive(Debug, Default)]
pub(crate) struct Details {}

impl App {
    pub(crate) fn details_event(&mut self, event: Event) -> Task<Message> {
        match event {
            Event::Toggle => {
                let write = self.change_background(|preference| {
                    preference.details_visible = !preference.details_visible;
                });
                Task::batch([write, self.details_shown()])
            }
        }
    }

    /// Whether the card is asked for.
    pub fn details_visible(&self) -> bool {
        self.chat_background.details_visible
    }

    /// It is seen, another thread is shown, or its folder may have changed: read it again.
    pub(crate) fn details_shown(&mut self) -> Task<Message> {
        Task::none()
    }

    /// The card, under the bar at the right of the chat.
    pub(crate) fn details_view(&self) -> Element<'_, Message> {
        space().into()
    }
}
