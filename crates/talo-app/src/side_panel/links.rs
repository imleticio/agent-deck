//! The issues and pull requests linked to the thread.

use iced::Element;
use iced::Task;
use iced::widget::space;

use super::{At, TabId};
use crate::{App, Message};

#[derive(Debug, Clone)]
pub enum Event {}

#[derive(Debug, Default)]
pub(crate) struct Links {}

impl App {
    pub(crate) fn links_event(&mut self, event: Event) -> Task<Message> {
        match event {}
    }

    pub(super) fn links_shown(&mut self, _at: &At) -> Task<Message> {
        Task::none()
    }

    pub(super) fn links_closed(&mut self, _tab: TabId) {}

    pub(super) fn links_title(&self, _tab: TabId) -> Option<String> {
        None
    }

    pub(super) fn links_view(&self, _at: &At) -> Element<'_, Message> {
        space().into()
    }
}
