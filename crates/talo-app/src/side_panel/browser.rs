//! A web view inside the panel.

use iced::Element;
use iced::Task;
use iced::widget::space;

use super::{At, TabId};
use crate::{App, Message};

#[derive(Debug, Clone)]
pub enum Event {}

#[derive(Debug, Default)]
pub(crate) struct Browsers {}

impl App {
    pub(crate) fn browser_event(&mut self, event: Event) -> Task<Message> {
        match event {}
    }

    pub(super) fn browser_shown(&mut self, _at: &At) -> Task<Message> {
        Task::none()
    }

    pub(super) fn browser_closed(&mut self, _tab: TabId) {}

    pub(super) fn browser_title(&self, _tab: TabId) -> Option<String> {
        None
    }

    pub(super) fn browser_view(&self, _at: &At) -> Element<'_, Message> {
        space().into()
    }

    /// The chevron of `Browser` in the launcher.
    pub(super) fn browser_choices(&self) -> Option<Element<'_, Message>> {
        None
    }
}
