//! A second chat beside the thread.

use iced::Element;
use iced::Task;
use iced::widget::space;

use super::{At, TabId};
use crate::{App, Message};

#[derive(Debug, Clone)]
pub enum Event {}

#[derive(Debug, Default)]
pub(crate) struct SideChats {}

impl App {
    pub(crate) fn side_chat_event(&mut self, event: Event) -> Task<Message> {
        match event {}
    }

    pub(super) fn side_chat_shown(&mut self, _at: &At) -> Task<Message> {
        Task::none()
    }

    pub(super) fn side_chat_closed(&mut self, _tab: TabId) {}

    pub(super) fn side_chat_title(&self, _tab: TabId) -> Option<String> {
        None
    }

    pub(super) fn side_chat_view(&self, _at: &At) -> Element<'_, Message> {
        space().into()
    }

    pub(super) fn can_open_side_chat(&self) -> bool {
        false
    }
}
