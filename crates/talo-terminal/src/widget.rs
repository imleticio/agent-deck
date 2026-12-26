//! The public API: a [`TerminalSession`] (shell, PTY, emulator, grid) and
//! [`terminal_view`], the iced widget that draws it, sends it keys and
//! the mouse, and resizes it (and its PTY) to the widget's bounds.
//!
//! Every session has its own id, PTY, output queue and GPU state, so
//! several can live in one window. The app owns the sessions and routes
//! each [`Event`] back with [`TerminalSession::update`].

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use ghostty_vt::terminal::ScrollViewport;
use iced::futures::channel::mpsc;
use iced::keyboard::{Key, Modifiers, key};
use iced::mouse::{self, ScrollDelta};
use iced::widget::shader::{self, Action};
use iced::{Element, Fill, Point, Rectangle, Size, Task, clipboard, keyboard, window};

use crate::config::Config;
use crate::keys::{self, Shortcut};
use crate::paste::PastedText;
use crate::pointer::{MouseAction, MouseInput, Surface};
use crate::pty::{Environment, OUTPUT_BUDGET, OutputQueue, Stopper, user_shell};
use crate::render::{CellSize, Fonts, TermPrimitive};
use crate::session::Session;
use crate::term::{Grid, WheelTarget};

/// Rows per mouse wheel notch, Ghostty's default for discrete scrolling.
const WHEEL_ROWS_PER_NOTCH: f32 = 3.0;

/// Time between the rows scrolled while a selection is dragged past an edge, as Ghostty.
const AUTOSCROLL_INTERVAL: Duration = Duration::from_millis(15);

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
    /// What it gets besides the environment of this process.
    pub environment: Environment,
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
            environment: Environment::default(),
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
    /// The wheel or trackpad over the widget, `at` points from its corner.
    Wheel { delta: ScrollDelta, at: Point, modifiers: Modifiers },
    /// A button or a move inside the widget, or a drag that started in it. A press also takes the
    /// focus.
    Mouse(MouseInput),
    /// A selection is being dragged past the top or bottom edge, `at` points from the corner.
    Autoscroll { at: Point },
    /// The clipboard's text after Cmd+V; `None` when it has none.
    Paste(Option<String>),
    /// The answers to [`TerminalSession::pending_paste`].
    ConfirmPaste,
    CancelPaste,
    /// The widget's bounds in logical points and the display's scale.
    Resized { size: Size, scale: f32 },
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
    /// The widget's size in logical points, once it is laid out.
    size: Option<Size>,
    wheel: Wheel,
    /// The name of the shell, the title until a program sets one.
    program: String,
    /// Only a focused session gets keys.
    focused: bool,
    /// Text waiting for the user's answer.
    pending_paste: Option<PastedText>,
    /// Keys whose press was not for the program, so neither is their release.
    withheld: Vec<key::Physical>,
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
        let mut session = Session::start_in(&options.shell, &args, cwd, &options.environment, cols, rows, config, move |event| {
            if queue.push(event) {
                let _ = tx.unbounded_send(());
            }
        });
        for warning in &config.warnings {
            session.on_output(format!("\x1b[33m{warning}\x1b[0m\r\n").as_bytes());
        }
        let program = Path::new(&options.shell).file_name().unwrap_or(options.shell.as_ref());
        let program = program.to_string_lossy().into_owned();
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
            size: None,
            wheel: Wheel::default(),
            program,
            focused: true,
            pending_paste: None,
            withheld: Vec::new(),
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
        self.session.exit_code().is_some()
    }

    /// What the shell exited with, once all its output was shown.
    pub fn exit_code(&self) -> Option<u32> {
        self.session.exit_code()
    }

    /// The shell could not start: the screen says why.
    pub fn failed_to_start(&self) -> bool {
        self.session.failed_to_start()
    }

    /// The title a program set (OSC 0 or 2), or the name of the shell.
    pub fn title(&self) -> String {
        self.session.title().unwrap_or_else(|| self.program.clone())
    }

    /// The program that the shell started and waits for, such as `npm`; `None` when the shell
    /// itself waits for a command. It asks the system, so do not call it to draw.
    pub fn program_in_front(&self) -> Option<String> {
        self.session.program_in_front()
    }

    /// What ends its program from another thread; `None`: it could not start.
    pub fn stopper(&self) -> Option<Stopper> {
        self.session.stopper()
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

    /// The text of a Cmd+V waiting for an answer: it has several lines (or one with its line
    /// break) and could run as commands, because the program has no bracketed paste. Ask the user
    /// and send [`EventKind::ConfirmPaste`] or [`EventKind::CancelPaste`]; until then nothing is
    /// sent and the session takes no keys but Esc, which cancels.
    pub fn pending_paste(&self) -> Option<&PastedText> {
        self.pending_paste.as_ref()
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
                if let Some(code) = batch.closed {
                    self.session.end(code);
                    self.pending_paste = None;
                }
                // More than one budget is waiting: take the rest in the
                // next update, after iced handles window events and draws.
                if batch.more {
                    return Task::done(event);
                }
            }
            EventKind::Key(key) => return self.key(&key),
            EventKind::Wheel { delta, at, modifiers } => self.scroll(delta, at, modifiers),
            EventKind::Mouse(input) => {
                if matches!(input.action, MouseAction::Press(_)) {
                    self.focused = true;
                }
                self.session.mouse(&input, &self.surface());
                self.refresh();
            }
            EventKind::Autoscroll { at } => {
                self.session.autoscroll(at, &self.surface());
                self.refresh();
            }
            EventKind::Paste(text) => self.paste(&text.unwrap_or_default()),
            EventKind::ConfirmPaste => {
                if let Some(text) = self.pending_paste.take() {
                    self.session.paste(&text);
                    self.refresh();
                }
            }
            EventKind::CancelPaste => self.pending_paste = None,
            EventKind::Resized { size, scale } => {
                if scale != self.scale {
                    self.scale = scale;
                    self.cell = self.fonts.cell(scale);
                }
                self.size = Some(size);
                self.relayout(size);
            }
            EventKind::Blur => self.focused = false,
        }
        Task::none()
    }

    /// Copies on Cmd+C, asks for the clipboard on Cmd+V and sends any other key to the program.
    fn key(&mut self, event: &keyboard::Event) -> Task<Event> {
        match event {
            keyboard::Event::KeyPressed { key, physical_key, repeat, .. } => {
                self.withheld.retain(|held| held != physical_key);
                let shortcut = keys::shortcut(event);
                if self.pending_paste.is_none() && shortcut.is_none() {
                    self.session.send_key(event);
                    self.refresh();
                    return Task::none();
                }
                self.withheld.push(*physical_key);
                if self.pending_paste.is_some() {
                    if *key == Key::Named(key::Named::Escape) {
                        self.pending_paste = None;
                    }
                    return Task::none();
                }
                let id = self.id;
                match shortcut {
                    Some(Shortcut::Copy) => {
                        self.session.selected_text().map_or_else(Task::none, clipboard::write)
                    }
                    Some(Shortcut::Paste) if !repeat && self.session.is_live() => clipboard::read()
                        .map(move |text| Event { id, kind: EventKind::Paste(text) }),
                    _ => Task::none(),
                }
            }
            keyboard::Event::KeyReleased { physical_key, .. } => {
                let withheld = self.withheld.iter().position(|held| held == physical_key);
                if let Some(i) = withheld {
                    self.withheld.remove(i);
                } else if self.pending_paste.is_none() {
                    self.session.send_key(event);
                    self.refresh();
                }
                Task::none()
            }
            keyboard::Event::ModifiersChanged(_) => Task::none(),
        }
    }

    /// Sends the clipboard's text, or keeps it until the user answers.
    fn paste(&mut self, clipboard: &str) {
        let text = PastedText::new(clipboard);
        if text.is_empty() || !self.session.is_live() || self.pending_paste.is_some() {
            return;
        }
        if self.session.paste_is_risky(&text) {
            self.pending_paste = Some(text);
        } else {
            self.session.paste(&text);
            self.refresh();
        }
    }

    /// The wheel goes to a program with the mouse, as arrows to another full-screen program, or
    /// moves the scrollback.
    fn scroll(&mut self, delta: ScrollDelta, at: Point, modifiers: Modifiers) {
        let target = self.session.wheel_target();
        if target == WheelTarget::Mouse {
            let notches = self.wheel.notches(delta, self.cell.height);
            // A wheel step is encoded as a press of its button.
            let action = MouseAction::Press(mouse::Button::Middle);
            let input = MouseInput { action, at, modifiers, time: Instant::now() };
            self.session.mouse_wheel(notches, &input, &self.surface());
            return;
        }
        let rows = self.wheel.lines(delta, self.cell.height);
        if rows == 0 {
            return;
        }
        if target == WheelTarget::Arrows {
            self.session.arrows(rows);
        } else {
            self.session.scroll(ScrollViewport::Delta(rows));
            self.refresh();
        }
    }

    fn surface(&self) -> Surface {
        let (cols, rows) = self.grid;
        let size = self.size.unwrap_or_else(|| {
            let points = |cells: u16, cell: f32| cells as f32 * cell / self.scale;
            Size::new(points(cols, self.cell.width), points(rows, self.cell.height))
        });
        Surface { cols, rows, cell: self.cell, scale: self.scale, size }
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
    /// A selection is being made: past an edge it scrolls.
    selecting: bool,
    /// The program wants the moves without a button too.
    tracks_hover: bool,
}

impl TermView {
    pub fn new(session: &TerminalSession) -> TermView {
        TermView {
            id: session.id,
            grid: session.frame.clone(),
            fonts: session.fonts.clone(),
            drawn_scale: session.drawn_scale.clone(),
            focused: session.focused,
            selecting: session.session.is_selecting(),
            tracks_hover: session.session.tracks_hover(),
        }
    }

    fn event(&self, kind: EventKind) -> Event {
        Event { id: self.id, kind }
    }

    fn mouse(&self, state: &ViewState, action: MouseAction) -> Option<Action<Event>> {
        let input = MouseInput {
            action,
            at: state.at,
            modifiers: state.modifiers,
            time: Instant::now(),
        };
        Some(Action::publish(self.event(EventKind::Mouse(input))))
    }
}

/// What the widget last reported to its session, and the mouse and modifiers it saw.
#[derive(Debug, Default)]
pub struct ViewState {
    /// Whose they are: another session may be shown at the same place.
    session: Option<SessionId>,
    reported: Option<(Size, f32)>,
    /// The window changed scale: the frame being drawn now has the new
    /// scale, so check again on the next one.
    rescaled: bool,
    modifiers: Modifiers,
    /// Buttons pressed inside the widget and not released yet.
    held: Vec<mouse::Button>,
    /// The last mouse position reported, in points from the widget's corner.
    at: Point,
    /// When a selection past an edge scrolls again.
    next_scroll: Option<Instant>,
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
        if state.session != Some(self.id) {
            let modifiers = state.modifiers;
            *state = ViewState { session: Some(self.id), modifiers, ..ViewState::default() };
        }
        // A drag goes on over other layers.
        let position = cursor.land().position_from(bounds.position());
        match event {
            iced::Event::Window(window::Event::Rescaled(scale)) => {
                self.drawn_scale.store(scale.to_bits(), Ordering::Relaxed);
                state.rescaled = true;
                Some(Action::request_redraw())
            }
            // Every frame: report bounds that changed since the last report,
            // so the session (and its PTY) gets the widget's size.
            iced::Event::Window(window::Event::RedrawRequested(now)) => {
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
                if self.selecting && !(0.0..=bounds.height).contains(&state.at.y) {
                    if let Some(next) = state.next_scroll.filter(|next| next > now) {
                        return Some(Action::request_redraw_at(next));
                    }
                    state.next_scroll = Some(*now + AUTOSCROLL_INTERVAL);
                    return Some(Action::publish(self.event(EventKind::Autoscroll { at: state.at })));
                }
                state.next_scroll = None;
                again.then(Action::request_redraw)
            }
            iced::Event::Keyboard(keyboard::Event::ModifiersChanged(modifiers)) => {
                state.modifiers = *modifiers;
                None
            }
            iced::Event::Keyboard(key) if self.focused => {
                Some(Action::publish(self.event(EventKind::Key(key.clone()))))
            }
            // Every widget sees every click: the one under it takes the
            // focus, the others lose it.
            iced::Event::Mouse(mouse::Event::ButtonPressed(button)) => {
                if let Some(at) = cursor.position_in(bounds) {
                    state.at = at;
                    if !state.held.contains(button) {
                        state.held.push(*button);
                    }
                    return self.mouse(state, MouseAction::Press(*button));
                }
                self.focused.then(|| Action::publish(self.event(EventKind::Blur)))
            }
            iced::Event::Mouse(mouse::Event::ButtonReleased(button)) => {
                let i = state.held.iter().position(|held| held == button)?;
                state.held.remove(i);
                state.at = position.unwrap_or(state.at);
                self.mouse(state, MouseAction::Release(*button))
            }
            iced::Event::Mouse(mouse::Event::CursorMoved { .. }) => {
                if state.held.is_empty() && !(self.tracks_hover && cursor.is_over(bounds)) {
                    return None;
                }
                state.at = position?;
                self.mouse(state, MouseAction::Move)
            }
            iced::Event::Mouse(mouse::Event::WheelScrolled { delta }) => {
                let (delta, modifiers) = (*delta, state.modifiers);
                let at = cursor.position_in(bounds)?;
                Some(Action::publish(self.event(EventKind::Wheel { delta, at, modifiers })).and_capture())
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
        self.steps(delta, cell_height, WHEEL_ROWS_PER_NOTCH)
    }

    /// Like [`Wheel::lines`], but one step per wheel notch: programs with the mouse decide how
    /// many rows a step is.
    pub fn notches(&mut self, delta: ScrollDelta, cell_height: f32) -> isize {
        self.steps(delta, cell_height, 1.0)
    }

    fn steps(&mut self, delta: ScrollDelta, cell_height: f32, per_notch: f32) -> isize {
        self.pending += match delta {
            ScrollDelta::Lines { y, .. } => y * per_notch * cell_height,
            ScrollDelta::Pixels { y, .. } => y,
        };
        let rows = (self.pending / cell_height).trunc();
        self.pending -= rows * cell_height;
        -(rows as isize)
    }
}
