//! The files of the thread's folder.

use iced::Element;
use iced::Task;
use iced::widget::space;

use super::{At, TabId};
use crate::{App, Message};

#[derive(Debug, Clone)]
pub enum Event {}

#[derive(Debug, Default)]
pub(crate) struct Folders {}

impl App {
    pub(crate) fn files_event(&mut self, event: Event) -> Task<Message> {
        match event {}
    }

    pub(super) fn files_shown(&mut self, _at: &At) -> Task<Message> {
        Task::none()
    }

    pub(super) fn files_closed(&mut self, _tab: TabId) {}

    pub(super) fn files_title(&self, _tab: TabId) -> Option<String> {
        None
    }

    pub(super) fn files_view(&self, _at: &At) -> Element<'_, Message> {
        space().into()
    }
}
