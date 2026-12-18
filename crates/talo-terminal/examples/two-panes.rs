//! Two terminals side by side, each with its own PTY and size (S5).
//!
//! ```sh
//! cargo run -p talo-terminal --example two-panes
//! ```
//!
//! The left pane starts focused; a click moves the focus, and only the
//! focused pane gets keys (the other one shows a hollow cursor). The window
//! closes when both shells exit.

use iced::widget::{container, row, rule};
use iced::{Element, Fill, Task};
use talo_terminal::config::{self, Paths};
use talo_terminal::{Event, SessionOptions, TerminalSession, terminal_view};

struct Panes {
    left: TerminalSession,
    right: TerminalSession,
}

fn main() -> iced::Result {
    let config = config::load(&Paths::from_env());
    for warning in &config.warnings {
        eprintln!("{warning}");
    }
    let options = SessionOptions {
        config,
        ..SessionOptions::default()
    };
    iced::application(move || boot(options.clone()), update, view)
        .title("Talo · two panes")
        .window_size((1200.0, 600.0))
        .run()
}

fn boot(options: SessionOptions) -> (Panes, Task<Event>) {
    let (left, left_output) = TerminalSession::spawn(options.clone());
    let (mut right, right_output) = TerminalSession::spawn(options);
    right.set_focused(false);
    (Panes { left, right }, Task::batch([left_output, right_output]))
}

fn update(panes: &mut Panes, event: Event) -> Task<Event> {
    // Each session ignores the events of the other.
    let task = Task::batch([panes.left.update(event.clone()), panes.right.update(event)]);
    if panes.left.is_closed() && panes.right.is_closed() {
        return iced::exit();
    }
    task
}

fn view(panes: &Panes) -> Element<'_, Event> {
    row![
        container(terminal_view(&panes.left)).width(Fill).height(Fill),
        rule::vertical(1),
        container(terminal_view(&panes.right)).width(Fill).height(Fill),
    ]
    .into()
}
