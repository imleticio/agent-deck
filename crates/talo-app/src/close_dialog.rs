//! The question before closing with agents running (HU #28 CA7 and CA8).

use iced::Element;
use iced::widget::{button, row, space, text};

use crate::theme::Palette;
use crate::{Message, paste_dialog, styles};

pub const BODY: &str = "Closing agent-deck stops them. Replies so far are kept.";
pub const CANCEL: &str = "Cancel";
pub const CONFIRM: &str = "Stop and Close";
/// `Stop and Close` once it was chosen.
pub const STOPPING: &str = "Stopping…";

/// Where the closing of the app is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Step {
    /// The question is shown.
    Asking,
    /// This many agents are being stopped; there is no way back.
    Stopping(usize),
    /// They are stopped; it exits when it hears that their messages are saved.
    Stopped(usize),
}

/// `1 agent is still working`, or `2 agents are still working`.
pub fn title(agents: usize) -> String {
    if agents == 1 {
        "1 agent is still working".to_owned()
    } else {
        format!("{agents} agents are still working")
    }
}

/// The dialog; `running` agents now.
pub(crate) fn view<'a>(p: &'static Palette, step: Step, running: usize) -> Element<'a, Message> {
    let (agents, confirm, enabled) = match step {
        Step::Asking => (running, CONFIRM, true),
        Step::Stopping(agents) | Step::Stopped(agents) => (agents, STOPPING, false),
    };
    let choice = |label, message| {
        button(text(label).size(13))
            .padding([6, 14])
            .on_press_maybe(enabled.then_some(message))
    };
    let buttons = row![
        space::horizontal(),
        choice(CANCEL, Message::CancelClose).style(styles::outline(p)),
        choice(confirm, Message::StopAndClose).style(styles::primary(p)),
    ]
    .spacing(8);
    paste_dialog::card(p, title(agents), BODY, buttons.into())
}
