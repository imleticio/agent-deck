//! S6 (alternate screen) and S8 (scrollback: wheel/trackpad, back to the
//! bottom when typing).

use std::sync::mpsc;
use std::time::{Duration, Instant};

use ghostty_vt::terminal::ScrollViewport;
use iced::keyboard::key::{Code, Physical};
use iced::keyboard::{Event, Key, Location, Modifiers};
use iced::mouse::ScrollDelta;
use terminal_render::app::Wheel;
use terminal_render::pty::PtyEvent;
use terminal_render::session::Session;
use terminal_render::term::{Grid, Term};

const SH: &str = "/usr/bin/env";
const SH_ARGS: &[&str] = &["PS1=$ ", "BASH_SILENCE_DEPRECATION_WARNING=1", "/bin/sh"];

fn rows(grid: &Grid) -> Vec<String> {
    (0..grid.rows.len() as u16).map(|y| grid.row_text(y)).collect()
}

#[test]
fn s6_leaving_the_alternate_screen_restores_the_previous_rows() {
    let mut term = Term::new(20, 4).unwrap();
    let mut grid = Grid::default();
    term.feed(b"$ ls\r\nfile1\r\n$ vim");
    term.sync(&mut grid).unwrap();
    let before = rows(&grid);
    assert_eq!(before, ["$ ls", "file1", "$ vim", ""]);

    term.feed(b"\x1b[?1049h\x1b[H\x1b[2Jvim screen\x1b[4;1H~");
    term.sync(&mut grid).unwrap();
    assert_eq!(rows(&grid), ["vim screen", "", "", "~"]);
    let alt_versions: Vec<u64> = grid.rows.iter().map(|r| r.version).collect();

    term.feed(b"\x1b[?1049l");
    term.sync(&mut grid).unwrap();
    assert_eq!(rows(&grid), before);
    assert_eq!(grid.cursor, Some((5, 2)), "cursor back where it was");
    // Every row is re-read, so the renderer reshapes the whole screen.
    for (row, old) in grid.rows.iter().zip(alt_versions) {
        assert_ne!(row.version, old);
    }
}

fn pump_until(
    session: &mut Session,
    rx: &mpsc::Receiver<PtyEvent>,
    done: impl Fn(&Session) -> bool,
) -> bool {
    let end = Instant::now() + Duration::from_secs(10);
    while !done(session) {
        let left = end.saturating_duration_since(Instant::now());
        match rx.recv_timeout(left) {
            Ok(PtyEvent::Output(bytes)) => session.on_output(&bytes),
            Ok(PtyEvent::Closed) | Err(_) => return done(session),
        }
    }
    true
}

fn key_a() -> Event {
    Event::KeyPressed {
        key: Key::Character("a".into()),
        modified_key: Key::Character("a".into()),
        physical_key: Physical::Code(Code::KeyA),
        location: Location::Standard,
        modifiers: Modifiers::empty(),
        text: Some("a".into()),
        repeat: false,
    }
}

/// The issue's CA8 example: `seq 1 5000`, scroll up to line `1`, type and
/// the view is back at the bottom.
#[test]
fn s8_seq_5000_scrolls_back_to_line_1_and_typing_returns_to_the_bottom() {
    let (tx, rx) = mpsc::channel();
    let mut s = Session::start(SH, SH_ARGS, 80, 24, move |e| {
        let _ = tx.send(e);
    });
    assert!(pump_until(&mut s, &rx, |s| s.grid().row_text(0) == "$"));
    s.input(b"seq 1 5000\r");
    let ok = pump_until(&mut s, &rx, |s| {
        s.grid().row_text(22) == "5000" && s.grid().row_text(23) == "$"
    });
    assert!(ok, "{:?}", rows(s.grid()));

    // One trackpad line up.
    s.scroll(ScrollViewport::Delta(-1));
    assert_eq!(s.grid().row_text(23), "5000");
    assert_eq!(s.grid().cursor, None, "the cursor row is off screen");

    // Far past the top stops at the first line: `$ seq 1 5000`, then `1`.
    s.scroll(ScrollViewport::Delta(-100_000));
    assert_eq!(s.grid().row_text(0), "$ seq 1 5000");
    assert_eq!(s.grid().row_text(1), "1");

    s.send_key(&key_a());
    let ok = pump_until(&mut s, &rx, |s| s.grid().row_text(23) == "$ a");
    assert!(ok, "{:?}", rows(s.grid()));
    assert_eq!(s.grid().row_text(22), "5000");
    assert_eq!(s.grid().cursor, Some((3, 23)));
}

#[test]
fn s8_scrollback_keeps_at_least_10000_lines_from_40_to_300_cols() {
    let lines: String = (1..=30_000).map(|n| format!("{n}\r\n")).collect();
    for cols in [40, 80, 300] {
        let mut term = Term::new(cols, 24).unwrap();
        let mut grid = Grid::default();
        term.feed(lines.as_bytes());
        term.scroll(ScrollViewport::Top);
        term.sync(&mut grid).unwrap();
        let first: usize = grid.row_text(0).parse().unwrap();
        // Lines `first..=30000` plus the empty last row; 24 rows on screen.
        let scrollback = 30_000 - first + 1 - 24;
        assert!(scrollback >= 10_000, "{cols} cols: {scrollback} lines (first visible {first})");
        assert!(first > 1, "{cols} cols: the scrollback is bounded");
    }
}

#[test]
fn s8_wheel_lines_and_trackpad_pixels_become_viewport_lines() {
    let mut wheel = Wheel::default();
    let cell_height = 34.0; // physical pixels
    // Trackpad: pixel deltas accumulate until a whole row; up (y > 0) goes
    // into the scrollback (negative viewport delta).
    let px = |y| ScrollDelta::Pixels { x: 0.0, y };
    assert_eq!(wheel.lines(px(10.0), cell_height), 0);
    assert_eq!(wheel.lines(px(10.0), cell_height), 0);
    assert_eq!(wheel.lines(px(20.0), cell_height), -1);
    // 6 px were left over: 6 + 62 = 2 rows.
    assert_eq!(wheel.lines(px(62.0), cell_height), -2);
    assert_eq!(wheel.lines(px(-68.0), cell_height), 2);
    // A mouse wheel notch is 3 rows (Ghostty's discrete multiplier).
    let notch = |y| ScrollDelta::Lines { x: 0.0, y };
    assert_eq!(wheel.lines(notch(1.0), cell_height), -3);
    assert_eq!(wheel.lines(notch(-2.0), cell_height), 6);
}
