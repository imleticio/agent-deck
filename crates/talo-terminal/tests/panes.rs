//! S5: two sessions side by side, each with its own PTY and size; what is
//! typed in one does not reach the other; a click moves the focus and only
//! the focused session gets keys.

use std::time::{Duration, Instant};

use iced::keyboard::key::{Code, Physical};
use iced::keyboard::{self, Key, Location, Modifiers};
use iced::widget::shader::Program;
use iced::{Event as IcedEvent, Point, Rectangle, mouse, window};
use talo_terminal::widget::{TermView, ViewState};
use talo_terminal::{Event, EventKind, SessionOptions, TerminalSession};

const SH: &str = "/usr/bin/env";
const SH_ARGS: &[&str] = &["PS1=$ ", "BASH_SILENCE_DEPRECATION_WARNING=1", "/bin/sh"];

/// The two panes of a 1000×500 window.
const LEFT: Rectangle = Rectangle { x: 0.0, y: 0.0, width: 600.0, height: 500.0 };
const RIGHT: Rectangle = Rectangle { x: 600.0, y: 0.0, width: 400.0, height: 500.0 };

fn spawn() -> TerminalSession {
    let (session, _wake) = TerminalSession::spawn(SessionOptions {
        shell: SH.to_string(),
        args: SH_ARGS.iter().map(|a| a.to_string()).collect(),
        ..SessionOptions::default()
    });
    session
}

/// Feeds output to both sessions until `done` holds (5 s at most).
fn pump_until(panes: &mut [&mut TerminalSession; 2], done: impl Fn(&[&mut TerminalSession; 2]) -> bool) -> bool {
    let end = Instant::now() + Duration::from_secs(5);
    while !done(panes) && Instant::now() < end {
        for s in panes.iter_mut() {
            let _ = s.update(Event { id: s.id(), kind: EventKind::Output });
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    done(panes)
}

/// What a widget for `session` with `bounds` publishes for `event`.
fn publish(session: &TerminalSession, state: &mut ViewState, event: &IcedEvent, bounds: Rectangle, cursor: mouse::Cursor) -> Option<Event> {
    let action = TermView::new(session).update(state, event, bounds, cursor)?;
    action.into_inner().0
}

/// Delivers `event` to both widgets, like iced does, and routes what they
/// publish to their sessions.
fn deliver(a: &mut TerminalSession, b: &mut TerminalSession, states: &mut [ViewState; 2], event: IcedEvent, cursor: mouse::Cursor) -> [Option<Event>; 2] {
    let [sa, sb] = states;
    let ea = publish(a, sa, &event, LEFT, cursor);
    let eb = publish(b, sb, &event, RIGHT, cursor);
    for e in [&ea, &eb].into_iter().flatten() {
        let _ = a.update(e.clone());
        let _ = b.update(e.clone());
    }
    [ea, eb]
}

fn click(at: Point) -> (IcedEvent, mouse::Cursor) {
    (IcedEvent::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)), mouse::Cursor::Available(at))
}

fn key_x() -> IcedEvent {
    IcedEvent::Keyboard(keyboard::Event::KeyPressed {
        key: Key::Character("x".into()),
        modified_key: Key::Character("x".into()),
        physical_key: Physical::Code(Code::KeyX),
        location: Location::Standard,
        modifiers: Modifiers::empty(),
        text: Some("x".into()),
        repeat: false,
    })
}

fn screen(s: &TerminalSession) -> String {
    (0..s.grid().rows.len() as u16).map(|y| s.grid().row_text(y)).collect::<Vec<_>>().join("\n")
}

#[test]
fn s5_two_sessions_have_their_own_pty_screen_and_size() {
    let (mut a, mut b) = (spawn(), spawn());
    assert_ne!(a.id(), b.id());
    let ready = |p: &[&mut TerminalSession; 2]| p.iter().all(|s| s.grid().row_text(0) == "$");
    assert!(pump_until(&mut [&mut a, &mut b], ready));

    // Each widget reports its own pane.
    let mut states = [ViewState::default(), ViewState::default()];
    let scale = IcedEvent::Window(window::Event::Rescaled(2.0));
    deliver(&mut a, &mut b, &mut states, scale, mouse::Cursor::Unavailable);
    let redraw = IcedEvent::Window(window::Event::RedrawRequested(Instant::now()));
    let [ra, rb] = deliver(&mut a, &mut b, &mut states, redraw, mouse::Cursor::Unavailable);
    assert!(ra.is_some() && rb.is_some(), "both panes report their size");
    assert!(a.grid().cols > b.grid().cols, "600 vs 400 points: {} vs {}", a.grid().cols, b.grid().cols);
    assert_eq!(a.grid().rows.len(), b.grid().rows.len());

    a.input(b"echo izquierda; stty size\r");
    b.input(b"stty size\r");
    let done = |p: &[&mut TerminalSession; 2]| p[0].grid().row_text(3) == "$" && p[1].grid().row_text(2) == "$";
    assert!(pump_until(&mut [&mut a, &mut b], done), "A:\n{}\nB:\n{}", screen(&a), screen(&b));
    assert_eq!(a.grid().row_text(1), "izquierda");
    assert_eq!(a.grid().row_text(2), format!("{} {}", a.grid().rows.len(), a.grid().cols));
    assert_eq!(b.grid().row_text(1), format!("{} {}", b.grid().rows.len(), b.grid().cols));
    assert!(!screen(&b).contains("izquierda"), "B:\n{}", screen(&b));
}

#[test]
fn s5_a_click_moves_the_focus_and_only_the_focused_session_gets_keys() {
    let (mut a, mut b) = (spawn(), spawn());
    b.set_focused(false);
    assert!(a.is_focused() && !b.is_focused());
    let ready = |p: &[&mut TerminalSession; 2]| p.iter().all(|s| s.grid().row_text(0) == "$");
    assert!(pump_until(&mut [&mut a, &mut b], ready));
    let mut states = [ViewState::default(), ViewState::default()];

    // A key goes to A only.
    let [ka, kb] = deliver(&mut a, &mut b, &mut states, key_x(), mouse::Cursor::Unavailable);
    assert!(matches!(ka, Some(Event { kind: EventKind::Key(_), .. })), "{ka:?}");
    assert!(kb.is_none(), "the unfocused pane publishes no key: {kb:?}");

    // A click in the right pane moves the focus to B.
    let (event, cursor) = click(Point::new(800.0, 250.0));
    deliver(&mut a, &mut b, &mut states, event, cursor);
    assert!(!a.is_focused() && b.is_focused());

    let [ka, kb] = deliver(&mut a, &mut b, &mut states, key_x(), mouse::Cursor::Unavailable);
    assert!(ka.is_none(), "{ka:?}");
    assert!(matches!(kb, Some(Event { kind: EventKind::Key(_), .. })), "{kb:?}");

    let done = |p: &[&mut TerminalSession; 2]| p[0].grid().row_text(0) == "$ x" && p[1].grid().row_text(0) == "$ x";
    assert!(pump_until(&mut [&mut a, &mut b], done), "A:\n{}\nB:\n{}", screen(&a), screen(&b));

    // A click back in the left pane.
    let (event, cursor) = click(Point::new(100.0, 250.0));
    deliver(&mut a, &mut b, &mut states, event, cursor);
    assert!(a.is_focused() && !b.is_focused());
}
