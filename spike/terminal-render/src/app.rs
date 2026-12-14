//! The iced application: owns the session on the UI thread, receives PTY
//! output as messages, sends keys to the shell and redraws the grid.

use std::sync::Arc;

use iced::futures::channel::mpsc;
use iced::keyboard;
use iced::widget::shader;
use iced::{Element, Fill, Size, Subscription, Task};

use crate::pty::{PtyEvent, user_shell};
use crate::render::{Fonts, TermView};
use crate::session::Session;
use crate::term::Grid;

/// Fixed grid until resize lands (T3).
pub const COLS: u16 = 80;
pub const ROWS: u16 = 24;

#[derive(Debug, Clone)]
pub enum Message {
    Pty(PtyEvent),
    Key(keyboard::Event),
}

pub struct App {
    session: Session,
    frame: Arc<Grid>,
    fonts: Fonts,
}

/// Window size that fits the fixed grid at scale 1.
pub fn window_size(fonts: &Fonts) -> Size {
    let cell = fonts.cell(1.0);
    Size::new(COLS as f32 * cell.width, ROWS as f32 * cell.height)
}

impl App {
    pub fn boot(fonts: Fonts) -> (App, Task<Message>) {
        let (tx, rx) = mpsc::unbounded();
        let shell = user_shell();
        // macOS terminals (Ghostty included) start a login shell.
        let session = Session::start(&shell, &["-l"], COLS, ROWS, move |event| {
            let _ = tx.unbounded_send(event);
        });
        let frame = Arc::new(session.grid().clone());
        let app = App {
            session,
            frame,
            fonts,
        };
        (app, Task::run(rx, Message::Pty))
    }

    pub fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Pty(PtyEvent::Output(bytes)) => {
                self.session.on_output(&bytes);
                self.frame = Arc::new(self.session.grid().clone());
            }
            // The shell exited: close like Ghostty does.
            Message::Pty(PtyEvent::Closed) => return iced::exit(),
            Message::Key(event) => self.session.send_key(&event),
        }
        Task::none()
    }

    pub fn view(&self) -> Element<'_, Message> {
        shader(TermView {
            grid: self.frame.clone(),
            fonts: self.fonts.clone(),
        })
        .width(Fill)
        .height(Fill)
        .into()
    }

    pub fn subscription(&self) -> Subscription<Message> {
        keyboard::listen().map(Message::Key)
    }
}
