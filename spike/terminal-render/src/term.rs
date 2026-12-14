//! Terminal emulation with libghostty-vt (`ghostty-vt` crate) and the
//! [`Grid`]: a plain, `Send` copy of the visible screen for the renderer.
//!
//! The grid is refreshed through the render state API, reading only the
//! rows libghostty marks dirty since the last frame.

use ghostty_vt::render::{CellIterator, Dirty, RowIterator};
use ghostty_vt::style::RgbColor;
use ghostty_vt::{Event, RenderState, Terminal, TerminalOptions};

/// Default colors until the Ghostty config loader (T4) provides them.
pub const DEFAULT_FG: [u8; 3] = [0xbd, 0xbd, 0xbd];
pub const DEFAULT_BG: [u8; 3] = [0x09, 0x09, 0x09];

/// One visible row. `version` changes whenever the row is re-read, so the
/// renderer only reshapes rows that changed.
#[derive(Clone, Debug, Default)]
pub struct GridRow {
    /// One entry per cell: its grapheme, or `" "` for an empty cell.
    /// T2 adds per-cell style here.
    pub cells: Vec<String>,
    pub version: u64,
}

#[derive(Clone, Debug, Default)]
pub struct Grid {
    pub cols: u16,
    pub rows: Vec<GridRow>,
    /// Cursor (x, y) in viewport cells, `None` when hidden or off screen.
    pub cursor: Option<(u16, u16)>,
    pub fg: [u8; 3],
    pub bg: [u8; 3],
    pub cursor_color: Option<[u8; 3]>,
}

impl Grid {
    /// The text of row `y`, without trailing blanks. Empty when out of range.
    pub fn row_text(&self, y: u16) -> String {
        self.rows
            .get(y as usize)
            .map(|row| row.cells.concat().trim_end().to_string())
            .unwrap_or_default()
    }
}

pub struct Term {
    terminal: Terminal,
    state: RenderState,
    row_iter: RowIterator,
    cell_iter: CellIterator,
    next_version: u64,
}

impl Term {
    pub fn new(cols: u16, rows: u16) -> Result<Term, ghostty_vt::Error> {
        let mut terminal = Terminal::new(TerminalOptions {
            cols,
            rows,
            ..Default::default()
        })?;
        let [r, g, b] = DEFAULT_FG;
        terminal.set_default_fg_color(Some(RgbColor { r, g, b }))?;
        let [r, g, b] = DEFAULT_BG;
        terminal.set_default_bg_color(Some(RgbColor { r, g, b }))?;
        Ok(Term {
            terminal,
            state: RenderState::new()?,
            row_iter: RowIterator::new()?,
            cell_iter: CellIterator::new()?,
            next_version: 1,
        })
    }

    /// Parses shell output. Returns the bytes the terminal wants written
    /// back to the PTY (query replies such as device attributes).
    pub fn feed(&mut self, bytes: &[u8]) -> Vec<u8> {
        self.terminal.vt_write(bytes);
        let mut reply = Vec::new();
        for event in self.terminal.events() {
            // Bell, title, clipboard… are handled in later tasks.
            if let Event::PtyWrite(data) = event {
                reply.extend_from_slice(&data);
            }
        }
        reply
    }

    /// Copies the rows that changed since the last call into `grid`.
    /// Returns whether anything changed.
    pub fn sync(&mut self, grid: &mut Grid) -> Result<bool, ghostty_vt::Error> {
        let snapshot = self.state.update(&self.terminal)?;
        if snapshot.dirty()? == Dirty::Clean {
            return Ok(false);
        }

        let cols = snapshot.cols()?;
        let rows = snapshot.rows()? as usize;
        if grid.cols != cols || grid.rows.len() != rows {
            grid.cols = cols;
            grid.rows = vec![GridRow::default(); rows];
        }

        let colors = snapshot.colors()?;
        grid.fg = rgb(colors.foreground);
        grid.bg = rgb(colors.background);
        grid.cursor_color = colors.cursor.map(rgb);

        let cursor = snapshot.cursor()?;
        grid.cursor = cursor
            .viewport
            .filter(|_| cursor.visible)
            .map(|v| (v.x, v.y));

        let mut row_iter = self.row_iter.update(&snapshot)?;
        while let Some((y, row)) = row_iter.next_dirty() {
            let Some(out) = grid.rows.get_mut(y as usize) else {
                continue;
            };
            out.cells.clear();
            let mut cell_iter = self.cell_iter.update(row)?;
            while let Some(cell) = cell_iter.next() {
                let mut text = String::new();
                cell.graphemes_utf8(&mut text)?;
                if text.is_empty() {
                    text.push(' ');
                }
                out.cells.push(text);
            }
            out.version = self.next_version;
            self.next_version += 1;
        }
        snapshot.clean()?;
        Ok(true)
    }
}

fn rgb(c: RgbColor) -> [u8; 3] {
    [c.r, c.g, c.b]
}
