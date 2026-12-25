//! What changed in the thread's folder.

use iced::Element;
use iced::Task;
use iced::widget::space;

use talo_core::diff::Scope;

use super::{At, Kind, TabId};
use crate::{App, Message};

#[derive(Debug, Clone)]
pub enum Event {}

#[derive(Debug, Default)]
pub(crate) struct Diffs {}

impl App {
    pub(crate) fn diff_event(&mut self, event: Event) -> Task<Message> {
        match event {}
    }

    /// Opens the diff on the changes of `scope`.
    pub(crate) fn open_diff(&mut self, _scope: Scope) -> Task<Message> {
        self.open_tab(Kind::Diff).1
    }

    pub(super) fn diff_shown(&mut self, _at: &At) -> Task<Message> {
        Task::none()
    }

    pub(super) fn diff_closed(&mut self, _tab: TabId) {}

    pub(super) fn diff_title(&self, _tab: TabId) -> Option<String> {
        None
    }

    pub(super) fn diff_view(&self, _at: &At) -> Element<'_, Message> {
        space().into()
    }
}
