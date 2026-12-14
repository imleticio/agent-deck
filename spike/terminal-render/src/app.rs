//! The iced application: owns the session on the UI thread, receives PTY
//! output as messages, sends keys to the shell, follows the window size and
//! scale factor, scrolls with the wheel and redraws the grid.

use std::sync::Arc;

use ghostty_vt::terminal::ScrollViewport;
use iced::futures::channel::mpsc;
use iced::mouse::{self, ScrollDelta};
use iced::widget::shader;
use iced::{Element, Event, Fill, Size, Subscription, Task, event, keyboard, window};

use crate::config::Config;
use crate::pty::{OUTPUT_BUDGET, OutputQueue, user_shell};
use crate::render::{CellSize, Fonts, TermView};
use crate::session::Session;
use crate::term::Grid;

/// Grid of the first window, until the window reports its real size.
pub const COLS: u16 = 80;
pub const ROWS: u16 = 24;

/// A command typed into the shell at startup, for scripted measurements
/// (S11): `TERMINAL_RENDER_RUN='time cat /tmp/big.txt' cargo run --release`.
pub const RUN_ENV: &str = "TERMINAL_RENDER_RUN";

/// Rows per mouse wheel notch, Ghostty's default for discrete scrolling.
const WHEEL_ROWS_PER_NOTCH: f32 = 3.0;

#[derive(Debug, Clone)]
pub enum Message {
    /// PTY output is waiting in the [`OutputQueue`].
    Output,
    Key(keyboard::Event),
    Window(window::Id, window::Event),
    ScaleFactor(f32),
    Wheel(ScrollDelta),
}

pub struct App {
    session: Session,
    output: OutputQueue,
    frame: Arc<Grid>,
    fonts: Fonts,
    /// Window inner size in logical points.
    window: Size,
    scale: f32,
    /// Cell size in physical pixels at `scale`.
    cell: CellSize,
    grid: (u16, u16),
    wheel: Wheel,
}

/// Window size that fits the first grid at scale 1.
pub fn window_size(fonts: &Fonts) -> Size {
    let cell = fonts.cell(1.0);
    Size::new(COLS as f32 * cell.width, ROWS as f32 * cell.height)
}

/// Columns and rows that fit a window of `window` logical points at
/// `scale`, with `cell` measured in physical pixels at that scale (S5, S9).
/// Partial cells do not count; the grid is at least 1×1.
pub fn grid_size(window: Size, scale: f32, cell: CellSize) -> (u16, u16) {
    let fit = |points: f32, cell: f32| ((points * scale / cell).floor() as u16).max(1);
    (fit(window.width, cell.width), fit(window.height, cell.height))
}

/// Turns wheel and trackpad deltas into viewport rows (S8). Trackpad
/// pixels accumulate until they make a whole row.
#[derive(Debug, Default)]
pub struct Wheel {
    /// Physical pixels scrolled that did not make a whole row yet.
    pending: f32,
}

impl Wheel {
    /// The viewport delta for `delta` with rows `cell_height` physical
    /// pixels tall: negative moves up into the scrollback.
    pub fn lines(&mut self, delta: ScrollDelta, cell_height: f32) -> isize {
        self.pending += match delta {
            ScrollDelta::Lines { y, .. } => y * WHEEL_ROWS_PER_NOTCH * cell_height,
            ScrollDelta::Pixels { y, .. } => y,
        };
        let rows = (self.pending / cell_height).trunc();
        self.pending -= rows * cell_height;
        -(rows as isize)
    }
}

impl App {
    /// Starts the shell with the colors of `config`. Config warnings (S15)
    /// are written on screen, in yellow, above the shell's first prompt.
    pub fn boot(fonts: Fonts, config: Config) -> (App, Task<Message>) {
        // One wake-up message per batch of output, not one per read (S11).
        let (tx, rx) = mpsc::unbounded();
        let output = OutputQueue::default();
        let queue = output.clone();
        let shell = user_shell();
        // macOS terminals (Ghostty included) start a login shell.
        let mut session = Session::start_with_config(&shell, &["-l"], COLS, ROWS, &config, move |event| {
            if queue.push(event) {
                let _ = tx.unbounded_send(());
            }
        });
        for warning in &config.warnings {
            session.on_output(format!("\x1b[33m{warning}\x1b[0m\r\n").as_bytes());
        }
        if let Ok(command) = std::env::var(RUN_ENV) {
            session.input(format!("{command}\r").as_bytes());
        }
        let frame = Arc::new(session.grid().clone());
        let app = App {
            session,
            output,
            frame,
            window: window_size(&fonts),
            scale: 1.0,
            cell: fonts.cell(1.0),
            fonts,
            grid: (COLS, ROWS),
            wheel: Wheel::default(),
        };
        (app, Task::run(rx, |()| Message::Output))
    }

    pub fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Output => {
                let batch = self.output.take(OUTPUT_BUDGET);
                if !batch.bytes.is_empty() {
                    self.session.on_output(&batch.bytes);
                    self.refresh();
                }
                // The shell exited: close like Ghostty does.
                if batch.closed {
                    return iced::exit();
                }
                // More than one budget is waiting: take the rest in the
                // next update, after iced handles window events and draws.
                if batch.more {
                    return Task::done(Message::Output);
                }
            }
            Message::Key(event) => {
                self.session.send_key(&event);
                self.refresh();
            }
            Message::Window(id, window::Event::Opened { size, .. }) => {
                self.window = size;
                self.relayout();
                // The display's scale factor is not in the event.
                return window::scale_factor(id).map(Message::ScaleFactor);
            }
            Message::Window(_, window::Event::Resized(size)) => {
                self.window = size;
                self.relayout();
            }
            // Moved to a display with another scale: re-measure (S9).
            Message::Window(_, window::Event::Rescaled(scale)) | Message::ScaleFactor(scale) => {
                if scale != self.scale {
                    self.scale = scale;
                    self.cell = self.fonts.cell(scale);
                    self.relayout();
                }
            }
            Message::Window(..) => {}
            Message::Wheel(delta) => {
                let rows = self.wheel.lines(delta, self.cell.height);
                if rows != 0 {
                    self.session.scroll(ScrollViewport::Delta(rows));
                    self.refresh();
                }
            }
        }
        Task::none()
    }

    /// Resizes the session when the window fits another number of cells.
    /// Resize events that keep the same grid cost nothing.
    fn relayout(&mut self) {
        let grid = grid_size(self.window, self.scale, self.cell);
        if grid != self.grid {
            self.grid = grid;
            let (cols, rows) = grid;
            let (w, h) = (self.cell.width.round() as u32, self.cell.height.round() as u32);
            self.session.resize(cols, rows, w, h);
            self.refresh();
        }
    }

    fn refresh(&mut self) {
        self.frame = Arc::new(self.session.grid().clone());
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
        Subscription::batch([
            keyboard::listen().map(Message::Key),
            window::events().map(|(id, event)| Message::Window(id, event)),
            event::listen_with(|event, _status, _id| match event {
                Event::Mouse(mouse::Event::WheelScrolled { delta }) => Some(Message::Wheel(delta)),
                _ => None,
            }),
        ])
    }
}
