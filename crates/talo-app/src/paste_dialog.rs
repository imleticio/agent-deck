//! The question before pasting several lines into a program without bracketed paste (HU #45
//! CA4). The text waits in its terminal session ([`TerminalSession::pending_paste`]); this only
//! draws the question and names the messages that answer it.

use iced::widget::{button, column, container, opaque, row, space, stack, text};
use iced::{Color, Element, Fill, Theme, border};
use talo_terminal::{Event, EventKind, TerminalSession};

use crate::theme::{Palette, RADIUS_XL};
use crate::{Message, medium, styles};

pub const BODY: &str = "Each line may run as a command.";

/// `Paste 3 lines?`, or `Paste 1 line?`.
pub fn title(lines: usize) -> String {
    let noun = if lines == 1 { "line" } else { "lines" };
    format!("Paste {lines} {noun}?")
}

/// The message that closes the question of `session` without pasting; `None` when it asks nothing.
pub fn cancel(session: &TerminalSession) -> Option<Message> {
    answer(session, EventKind::CancelPaste)
}

/// The message that pastes the text `session` is asking about; `None` when it asks nothing.
pub fn confirm(session: &TerminalSession) -> Option<Message> {
    answer(session, EventKind::ConfirmPaste)
}

fn answer(session: &TerminalSession, kind: EventKind) -> Option<Message> {
    let id = session.id();
    session
        .pending_paste()
        .map(|_| Message::Terminal(Event { id, kind }))
}

/// The dialog, while `session` waits for an answer.
pub fn view<'a>(p: &'static Palette, session: &TerminalSession) -> Option<Element<'a, Message>> {
    let lines = session.pending_paste()?.lines();
    let choice = |label, message| {
        button(text(label).size(13))
            .padding([6, 14])
            .on_press_maybe(message)
    };
    let buttons = row![
        space::horizontal(),
        choice("Cancel", cancel(session)).style(styles::outline(p)),
        choice("Paste", confirm(session)).style(styles::primary(p)),
    ]
    .spacing(8);
    Some(card(p, title(lines), BODY, buttons.into()))
}

/// A question centered over what it is about, which it dims.
pub(crate) fn card<'a>(
    p: &'static Palette,
    title: String,
    body: impl text::IntoFragment<'a>,
    buttons: Element<'a, Message>,
) -> Element<'a, Message> {
    let card = column![
        text(title).size(15).font(medium()),
        text(body).size(13).color(p.muted_foreground),
        buttons,
    ]
    .spacing(12);
    let card = container(card).padding(18).width(340).style(dialog(p));
    container(card).center(Fill).style(backdrop).into()
}

/// `panel` with the dialog over it; while it is there the panel gets no clicks. The layers are
/// there without a dialog too, so the panel keeps its state (scroll, text cursor) when it opens.
pub fn over<'a>(
    panel: Element<'a, Message>,
    dialog: Option<Element<'a, Message>>,
) -> Element<'a, Message> {
    let mut layers = stack![panel].width(Fill).height(Fill);
    if let Some(dialog) = dialog {
        layers = layers.push(opaque(dialog));
    }
    layers.into()
}

pub(crate) fn dialog(p: &'static Palette) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        text_color: Some(p.foreground),
        background: Some(p.card.into()),
        border: border::rounded(RADIUS_XL)
            .width(1)
            .color(styles::over(p.card, p.border)),
        ..container::Style::default()
    }
}

/// Dims the panel behind the dialog.
pub(crate) fn backdrop(_: &Theme) -> container::Style {
    container::Style {
        background: Some(
            Color {
                a: 0.4,
                ..Color::BLACK
            }
            .into(),
        ),
        ..container::Style::default()
    }
}
