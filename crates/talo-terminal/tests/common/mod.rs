//! Drives a terminal the way iced does, without a window: events go through the widget
//! ([`TermView`]) and what it publishes goes to the session. The clipboard is never touched:
//! what the session asks of it comes back as [`Request`]s.
#![allow(dead_code)]

use std::time::{Duration, Instant};

use iced::futures::{FutureExt, StreamExt};
use iced::keyboard::key::{Code, Named, Physical};
use iced::keyboard::{self, Key, Location, Modifiers};
use iced::mouse::{self, Button, ScrollDelta};
use iced::widget::shader::Program;
use iced::{Event as IcedEvent, Point, Rectangle, Size, Task, window};
use iced_runtime::{Action, clipboard};
use talo_terminal::config::Config;
use talo_terminal::render::{CellSize, Fonts};
use talo_terminal::widget::{TermView, ViewState};
use talo_terminal::{Event, EventKind, SessionOptions, TerminalSession};

/// Where the widget sits in the window.
const ORIGIN: Point = Point { x: 100.0, y: 50.0 };

/// What the session asked of the clipboard.
#[derive(Debug, PartialEq)]
pub enum Request {
    Read,
    Write(String),
}

pub struct Terminal {
    pub session: TerminalSession,
    state: ViewState,
    pub bounds: Rectangle,
    cell: CellSize,
    scale: f32,
}

/// `script` run by `/bin/sh` in an 80×24 terminal.
pub fn sh(script: &str) -> Terminal {
    start(script, 80, 24, 1.0, Config::default())
}

pub fn start(script: &str, cols: u16, rows: u16, scale: f32, config: Config) -> Terminal {
    let (session, _wake) = TerminalSession::spawn(SessionOptions {
        shell: "/bin/sh".into(),
        args: vec!["-c".into(), script.into()],
        cwd: Some("/".into()),
        cols,
        rows,
        config,
        ..SessionOptions::default()
    });
    let cell = Fonts::load().cell(scale);
    // Half a cell more than the grid needs, so rounding cannot drop a column.
    let size = Size::new(
        (cols as f32 + 0.5) * cell.width / scale,
        (rows as f32 + 0.5) * cell.height / scale,
    );
    let mut terminal = Terminal {
        session,
        state: ViewState::default(),
        bounds: Rectangle::new(ORIGIN, size),
        cell,
        scale,
    };
    terminal.window(window::Event::Rescaled(scale));
    terminal.redraw(Instant::now());
    assert_eq!(terminal.session.grid().cols, cols);
    assert_eq!(terminal.session.grid().rows.len(), rows as usize);
    terminal
}

impl Terminal {
    /// Delivers a window event and returns what the session asked of the clipboard.
    pub fn deliver(&mut self, event: IcedEvent, cursor: mouse::Cursor) -> Vec<Request> {
        let view = TermView::new(&self.session);
        let action = view.update(&mut self.state, &event, self.bounds, cursor);
        match action.and_then(|action| action.into_inner().0) {
            Some(event) => self.update(event.kind),
            None => Vec::new(),
        }
    }

    /// Sends `kind` to the session.
    pub fn update(&mut self, kind: EventKind) -> Vec<Request> {
        let id = self.session.id();
        requests(self.session.update(Event { id, kind }))
    }

    fn window(&mut self, event: window::Event) {
        self.deliver(IcedEvent::Window(event), mouse::Cursor::Unavailable);
    }

    pub fn redraw(&mut self, now: Instant) {
        self.window(window::Event::RedrawRequested(now));
    }

    /// Feeds output until `done` holds (10 s at most).
    pub fn pump(&mut self, done: impl Fn(&TerminalSession) -> bool) -> bool {
        let end = Instant::now() + Duration::from_secs(10);
        while !done(&self.session) && Instant::now() < end {
            self.update(EventKind::Output);
            std::thread::sleep(Duration::from_millis(5));
        }
        done(&self.session)
    }

    /// Waits until the screen contains `text`.
    pub fn wait_for(&mut self, text: &str) {
        let found = self.pump(|session| screen(session).contains(text));
        assert!(found, "no {text:?} in\n{}", screen(&self.session));
    }

    pub fn wait_closed(&mut self) {
        assert!(self.pump(TerminalSession::is_closed), "the shell exits");
    }

    pub fn screen(&self) -> String {
        screen(&self.session)
    }

    /// The window position `(col, row)` cells from the grid's corner; fractions are parts of a
    /// cell, and values outside the grid are outside the widget.
    pub fn at(&self, col: f32, row: f32) -> Point {
        Point::new(
            self.bounds.x + col * self.cell.width / self.scale,
            self.bounds.y + row * self.cell.height / self.scale,
        )
    }

    pub fn mouse(&mut self, event: mouse::Event, at: Point) {
        let requests = self.deliver(IcedEvent::Mouse(event), mouse::Cursor::Available(at));
        assert_eq!(requests, [], "the mouse never touches the clipboard");
    }

    pub fn press(&mut self, button: Button, at: Point) {
        self.mouse(mouse::Event::ButtonPressed(button), at);
    }

    pub fn release(&mut self, button: Button, at: Point) {
        self.mouse(mouse::Event::ButtonReleased(button), at);
    }

    pub fn move_to(&mut self, at: Point) {
        self.mouse(mouse::Event::CursorMoved { position: at }, at);
    }

    pub fn click(&mut self, at: Point) {
        self.press(Button::Left, at);
        self.release(Button::Left, at);
    }

    /// Presses the left button at `from`, moves to `to` and releases it there.
    pub fn drag(&mut self, from: Point, to: Point) {
        self.press(Button::Left, from);
        self.move_to(to);
        self.release(Button::Left, to);
    }

    /// Mouse wheel notches over the middle of the terminal; positive is up.
    pub fn wheel(&mut self, notches: f32) {
        let delta = ScrollDelta::Lines { x: 0.0, y: notches };
        let at = self.at(9.5, 4.5);
        self.mouse(mouse::Event::WheelScrolled { delta }, at);
    }

    pub fn modifiers(&mut self, modifiers: Modifiers) {
        let event = keyboard::Event::ModifiersChanged(modifiers);
        self.deliver(IcedEvent::Keyboard(event), mouse::Cursor::Unavailable);
    }

    pub fn key(&mut self, event: keyboard::Event) -> Vec<Request> {
        self.deliver(IcedEvent::Keyboard(event), mouse::Cursor::Unavailable)
    }

    pub fn copy(&mut self) -> Vec<Request> {
        self.key(press_char('c', Code::KeyC, Modifiers::LOGO))
    }

    /// Cmd+V with `text` in the clipboard (`None`: empty, or an image).
    pub fn paste(&mut self, text: Option<&str>) {
        let requests = self.key(press_char('v', Code::KeyV, Modifiers::LOGO));
        if requests.is_empty() {
            return;
        }
        assert_eq!(requests, [Request::Read]);
        let requests = self.update(EventKind::Paste(text.map(str::to_string)));
        assert_eq!(requests, []);
    }

    pub fn type_text(&mut self, text: &str) {
        for c in text.chars() {
            let event = press_char(c, Code::F20, Modifiers::empty());
            assert_eq!(self.key(event), []);
        }
    }

    pub fn escape(&mut self) {
        let key = Key::Named(Named::Escape);
        self.key(press(key, Code::Escape, Modifiers::empty(), Some("\u{1b}")));
    }

    /// The selected text of each row that has any.
    pub fn highlighted(&self) -> Vec<String> {
        let rows = self.session.grid().rows.iter();
        rows.filter_map(|row| {
            let (start, end) = row.selection?;
            let cells = &row.cells[start as usize..=end as usize];
            Some(cells.iter().map(|cell| cell.text.as_str()).collect())
        })
        .collect()
    }
}

pub fn screen(session: &TerminalSession) -> String {
    let rows = 0..session.grid().rows.len() as u16;
    let rows: Vec<String> = rows.map(|y| session.grid().row_text(y)).collect();
    rows.join("\n")
}

pub fn press(key: Key, code: Code, modifiers: Modifiers, text: Option<&str>) -> keyboard::Event {
    keyboard::Event::KeyPressed {
        key: key.clone(),
        modified_key: key,
        physical_key: Physical::Code(code),
        location: Location::Standard,
        modifiers,
        text: text.map(Into::into),
        repeat: false,
    }
}

pub fn press_char(c: char, code: Code, modifiers: Modifiers) -> keyboard::Event {
    let text = c.to_string();
    press(
        Key::Character(text.as_str().into()),
        code,
        modifiers,
        Some(&text),
    )
}

/// The clipboard requests of a task that ends at once.
fn requests(task: Task<Event>) -> Vec<Request> {
    let Some(mut stream) = iced_runtime::task::into_stream(task) else {
        return Vec::new();
    };
    let mut requests = Vec::new();
    // A read stays pending until its channel is answered: nobody answers it here.
    while let Some(Some(action)) = stream.next().now_or_never() {
        match action {
            Action::Clipboard(clipboard::Action::Read { .. }) => requests.push(Request::Read),
            Action::Clipboard(clipboard::Action::Write { contents, .. }) => {
                requests.push(Request::Write(contents));
            }
            _ => {}
        }
    }
    requests
}
