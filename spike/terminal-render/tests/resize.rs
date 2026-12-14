//! S5 (resize: PTY size + reflow) and S9 (HiDPI grid metrics).

use std::sync::mpsc;
use std::time::{Duration, Instant};

use iced::Size;
use terminal_render::app::grid_size;
use terminal_render::pty::PtyEvent;
use terminal_render::render::{CellSize, Fonts};
use terminal_render::session::Session;
use terminal_render::term::{Grid, Term};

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

fn rows(grid: &Grid) -> Vec<String> {
    (0..grid.rows.len() as u16).map(|y| grid.row_text(y)).collect()
}

/// The issue's CA5 example: `stty size` before and after growing the window.
#[test]
fn s5_stty_size_reports_the_new_rows_and_cols_after_resize() {
    let (tx, rx) = mpsc::channel();
    let mut s = Session::start(SH, SH_ARGS, 120, 40, move |e| {
        let _ = tx.send(e);
    });
    assert!(pump_until(&mut s, &rx, |s| s.grid().row_text(0) == "$"));

    s.input(b"stty size\r");
    assert!(pump_until(&mut s, &rx, |s| s.grid().row_text(2) == "$"), "{:?}", rows(s.grid()));
    assert_eq!(s.grid().row_text(1), "40 120");

    s.resize(160, 55, 8, 17);
    s.input(b"stty size\r");
    let ok = pump_until(&mut s, &rx, |s| s.grid().row_text(4) == "$");
    assert!(ok, "{:?}", rows(s.grid()));
    assert_eq!(s.grid().row_text(3), "55 160");
    assert_eq!(s.grid().cols, 160);
    assert_eq!(s.grid().rows.len(), 55);
}

const LINE: &str = "abcdefghijklmnopqrstuvwxyz0123";

#[test]
fn s5_resize_reflows_soft_wrapped_lines_without_cut_rows() {
    let mut term = Term::new(20, 5).unwrap();
    let mut grid = Grid::default();
    term.feed(format!("{LINE}\r\nnext").as_bytes());
    term.sync(&mut grid).unwrap();
    assert_eq!(rows(&grid)[..3], ["abcdefghijklmnopqrst", "uvwxyz0123", "next"]);

    term.resize(40, 5, 8, 17).unwrap();
    term.sync(&mut grid).unwrap();
    assert_eq!(grid.cols, 40);
    assert_eq!(rows(&grid), [LINE, "next", "", "", ""]);
    assert!(grid.rows.iter().all(|r| r.cells.len() == 40), "every row has the new width");
    assert_eq!(grid.cursor, Some((4, 1)));

    term.resize(20, 3, 8, 17).unwrap();
    term.sync(&mut grid).unwrap();
    assert_eq!(grid.rows.len(), 3);
    assert_eq!(rows(&grid), ["abcdefghijklmnopqrst", "uvwxyz0123", "next"]);
    assert!(grid.rows.iter().all(|r| r.cells.len() == 20));
}

#[test]
fn s5_s9_grid_size_from_window_size_scale_and_physical_cell() {
    // 800×480 logical points; the cell is measured in physical pixels.
    let at_1x = CellSize { width: 8.0, height: 17.0, baseline: 13.0 };
    let at_2x = CellSize { width: 16.0, height: 34.0, baseline: 26.0 };
    assert_eq!(grid_size(Size::new(800.0, 480.0), 1.0, at_1x), (100, 28));
    assert_eq!(grid_size(Size::new(800.0, 480.0), 2.0, at_2x), (100, 28));
    // Partial cells do not count.
    assert_eq!(grid_size(Size::new(807.9, 492.0), 1.0, at_1x), (100, 28));
    // A tiny or minimized window still has a 1×1 grid.
    assert_eq!(grid_size(Size::new(0.0, 0.0), 2.0, at_2x), (1, 1));
}

#[test]
fn s9_cell_is_measured_in_physical_pixels_at_each_scale() {
    let fonts = Fonts::load();
    let one = fonts.cell(1.0);
    let two = fonts.cell(2.0);
    assert!(one.width > 0.0);
    assert!((two.width - 2.0 * one.width).abs() < 0.5, "{one:?} vs {two:?}");
    // The default font is 13 pt (S15).
    assert_eq!(two.height, (13.0f32 * 1.2 * 2.0).round());
    assert!(two.baseline > one.baseline);
}
