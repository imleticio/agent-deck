//! The screen that takes the window when Talo's data could not be copied (HU #29 CA5). Nothing was
//! copied; agent-deck opens no data until the user retries or starts without Talo's.

use std::path::PathBuf;
use std::sync::Arc;

use iced::widget::{button, column, container, row, space, text};
use iced::{Element, Fill};
use talo_core::data_dir::FolderLock;

use crate::theme::Palette;
use crate::{Message, startup, styles};

/// A copy that failed, with what it takes to try it again.
#[derive(Debug, Clone)]
pub struct FailedCopy {
    pub talo: PathBuf,
    /// agent-deck's folder, locked.
    pub lock: Arc<FolderLock>,
    pub error: String,
    /// It is being tried again: the buttons wait.
    pub copying: bool,
}

impl FailedCopy {
    pub fn message(&self) -> String {
        format!(
            "Could not copy Talo's data: {}. Talo's data was not changed.",
            self.error.trim_end_matches('.')
        )
    }

    pub fn view<'a>(&self, p: &'static Palette) -> Element<'a, Message> {
        let choice = |label, message| {
            button(text(label).size(13))
                .padding([6, 14])
                .on_press_maybe((!self.copying).then_some(Message::Startup(message)))
        };
        let card = column![
            container(text(self.message()).size(14))
                .padding([8, 12])
                .width(Fill)
                .style(styles::banner(p)),
            row![
                space::horizontal(),
                choice("Start empty", startup::Message::StartEmpty).style(styles::outline(p)),
                choice("Retry", startup::Message::RetryCopy).style(styles::primary(p)),
            ]
            .spacing(8),
        ]
        .spacing(12)
        .max_width(560);
        container(card).padding(24).center(Fill).into()
    }
}
