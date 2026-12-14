//! S4 (SGR colors and attributes) and S7 (wide chars) through a real shell:
//! shell → PTY → libghostty-vt → per-cell grid the renderer draws.

use std::sync::mpsc;
use std::time::{Duration, Instant};

use ghostty_vt::style::{Palette, PaletteIndex};
use terminal_render::pty::PtyEvent;
use terminal_render::session::Session;
use terminal_render::term::{DEFAULT_BG, DEFAULT_FG, GridCell};

const SH: &str = "/usr/bin/env";
const SH_ARGS: &[&str] = &["PS1=$ ", "BASH_SILENCE_DEPRECATION_WARNING=1", "/bin/sh"];

fn pump_until(
    session: &mut Session,
    rx: &mpsc::Receiver<PtyEvent>,
    done: impl Fn(&Session) -> bool,
) -> bool {
    let end = Instant::now() + Duration::from_secs(5);
    while !done(session) {
        let left = end.saturating_duration_since(Instant::now());
        match rx.recv_timeout(left) {
            Ok(PtyEvent::Output(bytes)) => session.on_output(&bytes),
            Ok(PtyEvent::Closed) | Err(_) => return done(session),
        }
    }
    true
}

/// Starts `sh`, types `command` + Enter and waits for the prompt after its
/// one line of output. Returns the session with that output on row 1.
/// 200 columns, so the long printf command fits on row 0.
fn run(command: &str) -> Session {
    let (tx, rx) = mpsc::channel();
    let mut s = Session::start(SH, SH_ARGS, 200, 24, move |e| {
        let _ = tx.send(e);
    });
    assert!(pump_until(&mut s, &rx, |s| s.grid().row_text(0) == "$"));
    s.input(format!("{command}\r").as_bytes());
    let ok = pump_until(&mut s, &rx, |s| s.grid().row_text(2) == "$");
    assert!(ok, "rows: {:?}", (0..4).map(|y| s.grid().row_text(y)).collect::<Vec<_>>());
    s
}

/// The cell where `word` starts on row `y`, and the cells of the word.
fn word<'g>(s: &'g Session, y: u16, word: &str) -> &'g [GridCell] {
    let cells = &s.grid().rows[y as usize].cells;
    let text: Vec<&str> = cells.iter().map(|c| c.text.as_str()).collect();
    let n = word.chars().count();
    let at = (0..cells.len() - n)
        .find(|&i| text[i..i + n].concat() == word)
        .unwrap_or_else(|| panic!("{word:?} not on row {y}: {:?}", s.grid().row_text(y)));
    &cells[at..at + n]
}

fn rgb(index: u8) -> [u8; 3] {
    let c = Palette::default().get(PaletteIndex(index));
    [c.r, c.g, c.b]
}

/// The issue's CA4 example, verbatim.
const CA4: &str = r"printf '\e[31mrojo\e[0m \e[1;32mverde negrita\e[0m \e[38;5;208mnaranja256\e[0m \e[38;2;120;80;255mvioleta-truecolor\e[0m\n'";

#[test]
fn s4_issue_printf_colors_16_256_truecolor_and_bold() {
    let s = run(CA4);
    assert_eq!(s.grid().row_text(1), "rojo verde negrita naranja256 violeta-truecolor");

    for c in word(&s, 1, "rojo") {
        assert_eq!((c.fg, c.bg, c.bold), (rgb(1), None, false), "{c:?}");
    }
    for c in word(&s, 1, "verde negrita") {
        assert_eq!((c.fg, c.bold, c.italic, c.underline), (rgb(2), true, false, false), "{c:?}");
    }
    for c in word(&s, 1, "naranja256") {
        assert_eq!((c.fg, c.bold), (rgb(208), false), "{c:?}");
    }
    assert_eq!(rgb(208), [0xff, 0x87, 0x00], "xterm 256-color cube");
    for c in word(&s, 1, "violeta-truecolor") {
        assert_eq!(c.fg, [120, 80, 255], "{c:?}");
    }
    // SGR 0 resets: the spaces between words are default.
    let sp = &s.grid().rows[1].cells[4];
    assert_eq!((sp.text.as_str(), sp.fg, sp.bg, sp.bold), (" ", DEFAULT_FG, None, false));
}

#[test]
fn s4_italic_underline_inverse_and_backgrounds() {
    let s = run(r"printf '\e[3mitalica\e[0m \e[4msubrayado\e[0m \e[7minverso\e[0m \e[41mfondo16\e[0m \e[48;5;21mfondo256\e[0m \e[48;2;10;20;30mfondotc\e[0m\n'");
    for c in word(&s, 1, "italica") {
        assert_eq!((c.italic, c.bold, c.underline, c.fg), (true, false, false, DEFAULT_FG));
    }
    for c in word(&s, 1, "subrayado") {
        assert_eq!((c.underline, c.italic, c.bold), (true, false, false));
    }
    for c in word(&s, 1, "inverso") {
        assert_eq!((c.fg, c.bg), (DEFAULT_BG, Some(DEFAULT_FG)), "inverse swaps fg/bg");
    }
    for c in word(&s, 1, "fondo16") {
        assert_eq!((c.fg, c.bg), (DEFAULT_FG, Some(rgb(1))));
    }
    for c in word(&s, 1, "fondo256") {
        assert_eq!(c.bg, Some(rgb(21)));
    }
    for c in word(&s, 1, "fondotc") {
        assert_eq!(c.bg, Some([10, 20, 30]));
    }
}

#[test]
fn s7_cjk_and_emoji_take_two_cells_and_the_cursor_stays_aligned() {
    let (tx, rx) = mpsc::channel();
    let mut s = Session::start(SH, SH_ARGS, 80, 24, move |e| {
        let _ = tx.send(e);
    });
    assert!(pump_until(&mut s, &rx, |s| s.grid().row_text(0) == "$"));

    // Typed but not run: `$ echo "` is 8 cells, then ñ1 ␠1 á1 ␠1 漢2 字2 ␠1 🚀2 "1.
    s.input("echo \"ñ á 漢字 🚀\"".as_bytes());
    let typed = pump_until(&mut s, &rx, |s| s.grid().cursor == Some((20, 0)));
    assert!(typed, "cursor {:?}, row 0 {:?}", s.grid().cursor, s.grid().row_text(0));

    s.input(b"\r");
    assert!(pump_until(&mut s, &rx, |s| s.grid().row_text(2) == "$"));
    let grid = s.grid();
    assert_eq!(grid.row_text(1), "ñ á 漢字 🚀");
    let cells = &grid.rows[1].cells;
    let shape: Vec<(&str, bool)> = cells[..11].iter().map(|c| (c.text.as_str(), c.wide)).collect();
    assert_eq!(
        shape,
        [
            ("ñ", false),
            (" ", false),
            ("á", false),
            (" ", false),
            ("漢", true),
            ("", false), // spacer: second half of 漢
            ("字", true),
            ("", false),
            (" ", false),
            ("🚀", true),
            ("", false),
        ]
    );
    assert_eq!(cells.len(), 80, "the row keeps exactly 80 cells");
    assert_eq!(grid.cursor, Some((2, 2)));
}
