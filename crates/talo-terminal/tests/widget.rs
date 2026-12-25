//! S2: the widget fills the space its container gives it and resizes the
//! session's grid and PTY to that space, not to the window.

use std::time::{Duration, Instant};

use iced::widget::shader::Program;
use iced::{Event as IcedEvent, Point, Rectangle, Size, mouse, window};
use talo_terminal::render::Fonts;
use talo_terminal::widget::{TermView, ViewState, grid_size};
use talo_terminal::{Event, EventKind, SessionOptions, TerminalSession};

const SH: &str = "/usr/bin/env";
const SH_ARGS: &[&str] = &["PS1=$ ", "BASH_SILENCE_DEPRECATION_WARNING=1", "/bin/sh"];

fn spawn() -> TerminalSession {
    let (session, _wake) = TerminalSession::spawn(SessionOptions {
        shell: SH.to_string(),
        args: SH_ARGS.iter().map(|a| a.to_string()).collect(),
        ..SessionOptions::default()
    });
    session
}

/// Feeds output to the session until `done` holds (5 s at most).
fn pump_until(session: &mut TerminalSession, done: impl Fn(&TerminalSession) -> bool) -> bool {
    let end = Instant::now() + Duration::from_secs(5);
    while !done(session) && Instant::now() < end {
        let output = Event { id: session.id(), kind: EventKind::Output };
        let _ = session.update(output);
        std::thread::sleep(Duration::from_millis(10));
    }
    done(session)
}

/// What the widget publishes for `event` with `bounds`.
fn publish(view: &TermView, state: &mut ViewState, event: IcedEvent, bounds: Rectangle) -> Option<Event> {
    let action = view.update(state, &event, bounds, mouse::Cursor::Unavailable)?;
    action.into_inner().0
}

fn redraw() -> IcedEvent {
    IcedEvent::Window(window::Event::RedrawRequested(Instant::now()))
}

#[test]
fn s2_widget_resizes_the_grid_and_pty_to_its_bounds_not_the_window() {
    let mut session = spawn();
    assert!(pump_until(&mut session, |s| s.grid().row_text(0) == "$"));

    // A pane in the right half of a 1200×800 window: 500×300 points at x = 700.
    let bounds = Rectangle::new(Point::new(700.0, 40.0), Size::new(500.0, 300.0));
    let view = TermView::new(&session);
    let mut state = ViewState::default();
    let _ = publish(&view, &mut state, IcedEvent::Window(window::Event::Rescaled(2.0)), bounds);
    let resized = publish(&view, &mut state, redraw(), bounds).expect("the widget reports its size");
    assert!(
        matches!(resized.kind, EventKind::Resized { size, scale } if size == bounds.size() && scale == 2.0),
        "{resized:?}"
    );
    let _ = session.update(resized);

    // Same bounds on the next frame: nothing to report.
    assert!(publish(&view, &mut state, redraw(), bounds).is_none());

    let (cols, rows) = grid_size(bounds.size(), 2.0, Fonts::load().cell(2.0));
    assert!(cols < 80 || rows < 24, "the pane is smaller than the 80×24 start grid");
    assert_eq!((session.grid().cols, session.grid().rows.len()), (cols, rows as usize));

    session.input(b"stty size\r");
    let ok = pump_until(&mut session, |s| s.grid().row_text(2) == "$");
    assert!(ok, "{:?}", (0..4).map(|y| session.grid().row_text(y)).collect::<Vec<_>>());
    assert_eq!(session.grid().row_text(1), format!("{rows} {cols}"));
}

#[test]
fn s6_another_session_at_the_same_place_is_told_its_size() {
    let (one, two) = (spawn(), spawn());
    let bounds = Rectangle::new(Point::ORIGIN, Size::new(500.0, 300.0));
    let mut state = ViewState::default();
    for session in [&one, &two] {
        let view = TermView::new(session);
        let _ = publish(&view, &mut state, IcedEvent::Window(window::Event::Rescaled(2.0)), bounds);
        let resized = publish(&view, &mut state, redraw(), bounds).expect("it is told its size");
        assert_eq!(resized.id, session.id());
        assert!(matches!(resized.kind, EventKind::Resized { .. }));
        assert!(publish(&view, &mut state, redraw(), bounds).is_none());
    }
}
