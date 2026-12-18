//! The public API: a [`TerminalSession`] (shell, PTY, emulator, grid) and
//! [`terminal_view`], the iced widget that draws it, sends it keys and
//! wheel scrolls, and resizes it (and its PTY) to the widget's bounds.
//!
//! Every session has its own id, PTY, output queue and GPU state, so
//! several can live in one window. The app owns the sessions and routes
//! each [`Event`] back with [`TerminalSession::update`].

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

use ghostty_vt::terminal::ScrollViewport;
use iced::futures::channel::mpsc;
use iced::mouse::{self, ScrollDelta};
use iced::widget::shader::{self, Action};
use iced::{Element, Fill, Rectangle, Size, Task, keyboard, window};

use crate::config::Config;
use crate::pty::{OUTPUT_BUDGET, OutputQueue, user_shell};
use crate::render::{CellSize, Fonts, TermPrimitive};
use crate::session::Session;
use crate::term::Grid;

/// Rows per mouse wheel notch, Ghostty's default for discrete scrolling.
const WHEEL_ROWS_PER_NOTCH: f32 = 3.0;

/// Identifies a [`TerminalSession`] among all the sessions of the process.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SessionId(u64);

/// How to start a [`TerminalSession`].
#[derive(Debug, Clone)]
pub struct SessionOptions {
    /// The program to run: `$SHELL` (or `/bin/sh`) by default.
    pub shell: String,
    /// Its arguments: `-l` by default, a login shell like macOS terminals.
    pub args: Vec<String>,
    /// The shell's working directory; `None` is `$HOME`. A leading `~` is
    /// `$HOME`.
    pub cwd: Option<PathBuf>,
    /// The grid until the widget reports its size.
    pub cols: u16,
    pub rows: u16,
    /// Font and colors. Its warnings are written on screen, in yellow,
    /// above the shell's first prompt.
    pub config: Config,
}

impl Default for SessionOptions {
    fn default() -> SessionOptions {
        SessionOptions {
            shell: user_shell(),
            args: vec!["-l".to_string()],
            cwd: None,
            cols: 80,
            rows: 24,
            config: Config::default(),
        }
    }
}

/// A message for one session: route it to the [`TerminalSession`] whose
/// [`TerminalSession::id`] is `id`.
#[derive(Debug, Clone)]
pub struct Event {
    pub id: SessionId,
    pub kind: EventKind,
}

#[derive(Debug, Clone)]
pub enum EventKind {
    /// PTY output is waiting.
    Output,
    Key(keyboard::Event),
    Wheel(ScrollDelta),
    /// The widget's bounds in logical points and the display's scale.
    Resized { size: Size, scale: f32 },
    /// A click inside the widget: the session takes the focus.
    Focus,
    /// A click outside the widget: the session loses the focus.
    Blur,
}

/// A shell in a PTY with its emulator, driven from the UI thread. The PTY
/// is read on its own thread.
pub struct TerminalSession {
    id: SessionId,
    session: Session,
    output: OutputQueue,
    frame: Arc<Grid>,
    fonts: Fonts,
    /// The display scale the renderer last drew at (`f32` bits; 0 before
    /// the first frame).
    drawn_scale: Arc<AtomicU32>,
    /// The scale `cell` was measured at.
    scale: f32,
    /// Cell size in physical pixels at `scale`.
    cell: CellSize,
    grid: (u16, u16),
    wheel: Wheel,
    closed: bool,
    /// Only a focused session gets keys.
    focused: bool,
}

impl TerminalSession {
    /// Starts `options.shell`. The task wakes the session when output
    /// arrives; run it and route its events to [`TerminalSession::update`].
    /// If the shell cannot start, the error is on screen instead.
    pub fn spawn(options: SessionOptions) -> (TerminalSession, Task<Event>) {
        static NEXT_ID: AtomicU64 = AtomicU64::new(1);
        let id = SessionId(NEXT_ID.fetch_add(1, Ordering::Relaxed));
        let config = &options.config;
        // One wake-up message per batch of output, not one per read (S11).
        let (tx, rx) = mpsc::unbounded();
        let output = OutputQueue::default();
        let queue = output.clone();
        let args: Vec<&str> = options.args.iter().map(String::as_str).collect();
        let (cols, rows) = (options.cols, options.rows);
        let cwd = options.cwd.as_deref();
        let mut session = Session::start_in(&options.shell, &args, cwd, cols, rows, config, move |event| {
            if queue.push(event) {
                let _ = tx.unbounded_send(());
            }
        });
        for warning in &config.warnings {
            session.on_output(format!("\x1b[33m{warning}\x1b[0m\r\n").as_bytes());
        }
        let fonts = Fonts::new(&config.font_family.value, config.font_size.value);
        let terminal = TerminalSession {
            id,
            frame: Arc::new(session.grid().clone()),
            session,
            output,
            drawn_scale: Arc::new(AtomicU32::new(0)),
            scale: 1.0,
            cell: fonts.cell(1.0),
            fonts,
            grid: (cols, rows),
            wheel: Wheel::default(),
            closed: false,
            focused: true,
        };
        let task = Task::run(rx, move |()| Event {
            id,
            kind: EventKind::Output,
        });
        (terminal, task)
    }

    pub fn id(&self) -> SessionId {
        self.id
    }

    /// The visible screen as of the last update.
    pub fn grid(&self) -> &Grid {
        &self.frame
    }

    /// The shell exited and all its output was shown.
    pub fn is_closed(&self) -> bool {
        self.closed
    }

    /// Whether the session gets keys. A new session is focused; with
    /// several, unfocus all but one with [`TerminalSession::set_focused`].
    /// A click on a widget focuses its session and blurs the others.
    pub fn is_focused(&self) -> bool {
        self.focused
    }

    pub fn set_focused(&mut self, focused: bool) {
        self.focused = focused;
    }

    /// Sends bytes to the shell, as if typed.
    pub fn input(&mut self, bytes: &[u8]) {
        self.session.input(bytes);
    }

    /// Handles an event of this session; events of other sessions are
    /// ignored.
    pub fn update(&mut self, event: Event) -> Task<Event> {
        if event.id != self.id {
            return Task::none();
        }
        match event.kind {
            EventKind::Output => {
                let batch = self.output.take(OUTPUT_BUDGET);
                if !batch.bytes.is_empty() {
                    self.session.on_output(&batch.bytes);
                    self.refresh();
                }
                self.closed |= batch.closed;
                // More than one budget is waiting: take the rest in the
                // next update, after iced handles window events and draws.
                if batch.more {
                    return Task::done(event);
                }
            }
            EventKind::Key(key) => {
                self.session.send_key(&key);
                self.refresh();
            }
            EventKind::Wheel(delta) => {
                let rows = self.wheel.lines(delta, self.cell.height);
                if rows != 0 {
                    self.session.scroll(ScrollViewport::Delta(rows));
                    self.refresh();
                }
            }
            EventKind::Resized { size, scale } => {
                if scale != self.scale {
                    self.scale = scale;
                    self.cell = self.fonts.cell(scale);
                }
                self.relayout(size);
            }
            EventKind::Focus => self.focused = true,
            EventKind::Blur => self.focused = false,
        }
        Task::none()
    }

    /// Resizes the session when `size` fits another number of cells.
    /// Sizes that keep the same grid cost nothing.
    fn relayout(&mut self, size: Size) {
        let grid = grid_size(size, self.scale, self.cell);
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
}

/// The widget that draws `session`. It fills the space its container gives
/// it and resizes the session's grid and PTY to that space.
pub fn terminal_view(session: &TerminalSession) -> Element<'_, Event> {
    iced::widget::shader(TermView::new(session)).width(Fill).height(Fill).into()
}

/// The iced shader program behind [`terminal_view`].
pub struct TermView {
    id: SessionId,
    grid: Arc<Grid>,
    fonts: Fonts,
    drawn_scale: Arc<AtomicU32>,
    focused: bool,
}

impl TermView {
    pub fn new(session: &TerminalSession) -> TermView {
        TermView {
            id: session.id,
            grid: session.frame.clone(),
            fonts: session.fonts.clone(),
            drawn_scale: session.drawn_scale.clone(),
            focused: session.focused,
        }
    }

    fn event(&self, kind: EventKind) -> Event {
        Event { id: self.id, kind }
    }
}

/// What the widget last reported to its session.
#[derive(Debug, Default)]
pub struct ViewState {
    reported: Option<(Size, f32)>,
    /// The window changed scale: the frame being drawn now has the new
    /// scale, so check again on the next one.
    rescaled: bool,
}

impl shader::Program<Event> for TermView {
    type State = ViewState;
    type Primitive = TermPrimitive;

    fn update(
        &self,
        state: &mut ViewState,
        event: &iced::Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<Action<Event>> {
        match event {
            iced::Event::Window(window::Event::Rescaled(scale)) => {
                self.drawn_scale.store(scale.to_bits(), Ordering::Relaxed);
                state.rescaled = true;
                Some(Action::request_redraw())
            }
            // Every frame: report bounds that changed since the last report,
            // so the session (and its PTY) gets the widget's size.
            iced::Event::Window(window::Event::RedrawRequested(_)) => {
                let scale = f32::from_bits(self.drawn_scale.load(Ordering::Relaxed));
                if scale == 0.0 {
                    // Not drawn yet: the first frame tells the scale.
                    return Some(Action::request_redraw());
                }
                let again = std::mem::take(&mut state.rescaled);
                let report = (bounds.size(), scale);
                if state.reported != Some(report) {
                    state.reported = Some(report);
                    // Publishing redraws.
                    let (size, scale) = report;
                    return Some(Action::publish(self.event(EventKind::Resized { size, scale })));
                }
                again.then(Action::request_redraw)
            }
            iced::Event::Keyboard(key) if self.focused => {
                Some(Action::publish(self.event(EventKind::Key(key.clone()))))
            }
            // Every widget sees every click: the one under it takes the
            // focus, the others lose it.
            iced::Event::Mouse(mouse::Event::ButtonPressed(_)) => {
                let inside = cursor.is_over(bounds);
                match (inside, self.focused) {
                    (true, false) => Some(Action::publish(self.event(EventKind::Focus))),
                    (false, true) => Some(Action::publish(self.event(EventKind::Blur))),
                    _ => None,
                }
            }
            iced::Event::Mouse(mouse::Event::WheelScrolled { delta }) if cursor.is_over(bounds) => {
                Some(Action::publish(self.event(EventKind::Wheel(*delta))).and_capture())
            }
            _ => None,
        }
    }

    fn draw(&self, _state: &ViewState, _cursor: mouse::Cursor, _bounds: Rectangle) -> TermPrimitive {
        TermPrimitive {
            id: self.id.0,
            grid: self.grid.clone(),
            fonts: self.fonts.clone(),
            scale: self.drawn_scale.clone(),
            focused: self.focused,
        }
    }
}

/// Columns and rows that fit `size` logical points at `scale`, with `cell`
/// measured in physical pixels at that scale. Partial cells do not count;
/// the grid is at least 1×1.
pub fn grid_size(size: Size, scale: f32, cell: CellSize) -> (u16, u16) {
    let fit = |points: f32, cell: f32| ((points * scale / cell).floor() as u16).max(1);
    (fit(size.width, cell.width), fit(size.height, cell.height))
}

/// Turns wheel and trackpad deltas into viewport rows. Trackpad pixels
/// accumulate until they make a whole row.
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
