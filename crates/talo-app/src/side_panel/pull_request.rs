//! The pull request of the thread's branch.

use iced::Element;
use iced::Task;
use iced::widget::space;

use super::{At, TabId};
use crate::{App, Message};

#[derive(Debug, Clone)]
pub enum Event {}

#[derive(Debug, Default)]
pub(crate) struct PullRequests {}

impl App {
    pub(crate) fn pull_request_event(&mut self, event: Event) -> Task<Message> {
        match event {}
    }

    pub(super) fn pull_request_shown(&mut self, _at: &At) -> Task<Message> {
        Task::none()
    }

    pub(super) fn pull_request_closed(&mut self, _tab: TabId) {}

    pub(super) fn pull_request_title(&self, _tab: TabId) -> Option<String> {
        None
    }

    pub(super) fn pull_request_view(&self, _at: &At) -> Element<'_, Message> {
        space().into()
    }
}
