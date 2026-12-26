//! Terminal emulation with libghostty-vt (`ghostty-vt` crate) and the
//! [`Grid`]: a plain, `Send` copy of the visible screen for the renderer.
//!
//! The grid is refreshed through the render state API, reading only the
//! rows libghostty marks dirty since the last frame.

use ghostty_vt::key::{Encoder, Event as KeyEvent, OptionAsAlt};
use ghostty_vt::render::{CellIterator, Dirty, RowIterator};
use ghostty_vt::screen::{CellWide, Screen};
use ghostty_vt::selection::FormatOptions;
use ghostty_vt::style::{Palette, RgbColor, Underline};
use ghostty_vt::terminal::{Mode, ScrollViewport};
use ghostty_vt::{Event, RenderState, Terminal, TerminalOptions};

use iced::Point;

use crate::config::{self, Config};
use crate::pointer::{MouseInput, Pointer, Surface};

/// Colors without config: Ghostty's defaults.
pub const DEFAULT_FG: [u8; 3] = config::DEFAULT_FOREGROUND;
pub const DEFAULT_BG: [u8; 3] = config::DEFAULT_BACKGROUND;

/// Scrollback line cap. libghostty prunes whole pages, so it keeps a bit
/// less than the cap: 10,500 keeps >= 10,000 lines from 40 to 300 columns
/// (measured; narrower grids lose more per page, ~9,400 at 20 columns).
pub const SCROLLBACK_LINES: usize = 10_500;

/// What is kept of a title, which can have any length.
const TITLE_CHARS: usize = 200;

/// One visible row. `version` changes whenever the row is re-read, so the
/// renderer only reshapes rows that changed.
#[derive(Clone, Debug, Default)]
pub struct GridRow {
    pub cells: Vec<GridCell>,
    pub version: u64,
    /// The first and last selected columns. The cells already have the selection's colors.
    pub selection: Option<(u16, u16)>,
}

/// One cell with its resolved colors and attributes.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct GridCell {
    /// The grapheme, `" "` for an empty cell, `""` for the spacer that is
    /// the second half of a wide char.
    pub text: String,
    /// A wide char (CJK, emoji): it covers this cell and the spacer after it.
    pub wide: bool,
    /// Resolved through the palette; inverse and selection already applied.
    pub fg: [u8; 3],
    /// `None` is the terminal's default background.
    pub bg: Option<[u8; 3]>,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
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
    /// `cursor-text`: the color of the text under the block cursor.
    pub cursor_text: Option<[u8; 3]>,
}

impl Grid {
    /// The text of row `y`, without trailing blanks. Empty when out of range.
    pub fn row_text(&self, y: u16) -> String {
        self.rows
            .get(y as usize)
            .map(|row| row.cells.iter().map(|c| c.text.as_str()).collect::<String>().trim_end().to_string())
            .unwrap_or_default()
    }
}

pub struct Term {
    terminal: Terminal,
    state: RenderState,
    row_iter: RowIterator,
    cell_iter: CellIterator,
    next_version: u64,
    encoder: Encoder,
    cursor_text: Option<[u8; 3]>,
    selection_bg: Option<[u8; 3]>,
    selection_fg: Option<[u8; 3]>,
    pointer: Pointer,
}

/// Who gets the wheel (HU #45 CA5).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WheelTarget {
    /// The program asked for the mouse.
    Mouse,
    /// A full-screen program that did not (`less`): it gets arrow keys.
    Arrows,
    Scrollback,
}

impl Term {
    /// A terminal with the default colors.
    pub fn new(cols: u16, rows: u16) -> Result<Term, ghostty_vt::Error> {
        Term::with_config(cols, rows, &Config::default())
    }

    /// A terminal whose default colors and palette come from `config`
    /// (S12), so OSC color resets go back to them.
    pub fn with_config(cols: u16, rows: u16, config: &Config) -> Result<Term, ghostty_vt::Error> {
        // Scrollback by lines, not bytes: the 10 MB byte default keeps only
        // ~3,700 lines at 300 columns. No byte cap; the line cap bounds it.
        let mut terminal = Terminal::new(TerminalOptions {
            cols,
            rows,
            max_scrollback: usize::MAX,
        })?;
        terminal.set_scrollback_max_lines(Some(SCROLLBACK_LINES))?;
        let color = |[r, g, b]: [u8; 3]| RgbColor { r, g, b };
        terminal.set_default_fg_color(Some(color(config.foreground.value)))?;
        terminal.set_default_bg_color(Some(color(config.background.value)))?;
        terminal.set_default_cursor_color(config.cursor_color.value.map(color))?;
        let mut palette = Palette::default();
        for (out, entry) in palette.0.iter_mut().zip(&config.palette) {
            *out = color(entry.value);
        }
        terminal.set_default_color_palette(Some(palette))?;
        Ok(Term {
            terminal,
            state: RenderState::new()?,
            row_iter: RowIterator::new()?,
            cell_iter: CellIterator::new()?,
            next_version: 1,
            encoder: Encoder::new()?,
            cursor_text: config.cursor_text.value,
            selection_bg: config.selection_background.value,
            selection_fg: config.selection_foreground.value,
            pointer: Pointer::new()?,
        })
    }

    /// Encodes a key event with libghostty-vt's encoder, using the
    /// terminal's current modes (cursor keys, keypad, Kitty flags…) and
    /// Option as Alt. Empty when the key sends nothing.
    pub fn encode_key(&mut self, event: &KeyEvent) -> Vec<u8> {
        // `set_options_from_terminal` resets option-as-alt, so set it after.
        self.encoder
            .set_options_from_terminal(&self.terminal)
            .set_macos_option_as_alt(OptionAsAlt::True);
        let mut out = Vec::new();
        // Encoding only fails on allocation failure: send nothing then.
        let _ = self.encoder.encode_to_vec(event, &mut out);
        out
    }

    /// Resizes the grid; libghostty-vt reflows soft-wrapped lines of the
    /// primary screen (S5). Cell sizes are in physical pixels.
    pub fn resize(&mut self, cols: u16, rows: u16, cell_width: u32, cell_height: u32) -> Result<(), ghostty_vt::Error> {
        self.terminal.resize(cols, rows, cell_width, cell_height)
    }

    /// Moves the viewport through the scrollback (S8).
    pub fn scroll(&mut self, scroll: ScrollViewport) {
        self.terminal.scroll_viewport(scroll);
    }

    /// Handles a mouse event (HU #45) and returns the bytes for the program, if it asked for the
    /// mouse; if not (or not `live`: it exited), the mouse selects.
    pub fn mouse(&mut self, input: &MouseInput, surface: &Surface, live: bool) -> Vec<u8> {
        // Only fails on allocation failure: the event is lost then. Same below.
        self.pointer.handle(&self.terminal, input, surface, live).unwrap_or_default()
    }

    /// The bytes of `notches` wheel steps (negative: up) for a program with the mouse.
    pub fn mouse_wheel(&mut self, notches: isize, input: &MouseInput, surface: &Surface) -> Vec<u8> {
        self.pointer.wheel(&self.terminal, notches, input, surface).unwrap_or_default()
    }

    /// Scrolls one row while a selection is dragged past the top or bottom edge.
    pub fn autoscroll(&mut self, at: Point, surface: &Surface) {
        let _ = self.pointer.autoscroll(&self.terminal, at, surface);
    }

    /// The left button is making a selection.
    pub fn is_selecting(&self) -> bool {
        self.pointer.is_selecting()
    }

    pub fn wheel_target(&self) -> WheelTarget {
        let on = |mode| self.terminal.mode(mode).unwrap_or(false);
        if self.terminal.is_mouse_tracking().unwrap_or(false) {
            WheelTarget::Mouse
        } else if matches!(self.terminal.active_screen(), Ok(Screen::Alternate)) && on(Mode::ALT_SCROLL) {
            WheelTarget::Arrows
        } else {
            WheelTarget::Scrollback
        }
    }

    /// The program asked for every mouse move, also without a button.
    pub fn tracks_hover(&self) -> bool {
        self.terminal.mode(Mode::ANY_MOUSE).unwrap_or(false)
    }

    pub fn bracketed_paste(&self) -> bool {
        self.terminal.mode(Mode::BRACKETED_PASTE).unwrap_or(false)
    }

    pub fn clear_selection(&mut self) {
        let _ = self.terminal.set_selection(None);
    }

    /// The selected text, for the clipboard: without the blanks at the end of each line and with
    /// the lines split by the width joined. `None` when nothing is selected.
    pub fn selected_text(&self) -> Option<String> {
        let options = FormatOptions::new().with_unwrap(true).with_trim(true);
        let text = self.terminal.format_selection_alloc(options).ok()??;
        let text = String::from_utf8_lossy(&text).into_owned();
        (!text.is_empty()).then_some(text)
    }

    /// Parses shell output. Returns the bytes the terminal wants written
    /// back to the PTY (query replies such as device attributes).
    pub fn feed(&mut self, bytes: &[u8]) -> Vec<u8> {
        self.terminal.vt_write(bytes);
        let mut reply = Vec::new();
        for event in self.terminal.events() {
            // The title is read when it is shown; bell and clipboard are ignored.
            if let Event::PtyWrite(data) = event {
                reply.extend_from_slice(&data);
            }
        }
        reply
    }

    /// The title that a program set with OSC 0 or 2, in one line; `None` without one.
    pub fn title(&self) -> Option<String> {
        let title: String = self.terminal.title().ok()?.chars().filter(|c| !c.is_control()).take(TITLE_CHARS).collect();
        let title = title.trim();
        (!title.is_empty()).then(|| title.to_owned())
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
        let (default_fg, default_bg) = (grid.fg, grid.bg);
        grid.cursor_color = colors.cursor.map(rgb);
        grid.cursor_text = self.cursor_text;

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
            out.selection = row.selection()?.map(|s| (s.start_x, s.end_x));
            let mut cell_iter = self.cell_iter.update(row)?;
            while let Some(cell) = cell_iter.next() {
                let wide = cell.raw_cell()?.wide()?;
                let mut text = String::new();
                cell.graphemes_utf8(&mut text)?;
                if text.is_empty() && wide != CellWide::SpacerTail {
                    text.push(' ');
                }
                let style = cell.style()?;
                let mut fg = cell.fg_color()?.map(rgb).unwrap_or(default_fg);
                let mut bg = cell.bg_color()?.map(rgb);
                if style.inverse {
                    (fg, bg) = (bg.unwrap_or(default_bg), Some(fg));
                }
                let x = out.cells.len() as u16;
                // A wide char is highlighted whole, whichever half is selected.
                let (first, last) = match wide {
                    CellWide::Wide => (x, x + 1),
                    CellWide::SpacerTail => (x.saturating_sub(1), x),
                    _ => (x, x),
                };
                if out.selection.is_some_and(|(start, end)| first <= end && last >= start) {
                    let swapped = (bg.unwrap_or(default_bg), fg);
                    fg = self.selection_fg.unwrap_or(swapped.0);
                    bg = Some(self.selection_bg.unwrap_or(swapped.1));
                }
                out.cells.push(GridCell {
                    text,
                    wide: wide == CellWide::Wide,
                    fg,
                    bg,
                    bold: style.bold,
                    italic: style.italic,
                    underline: style.underline != Underline::None,
                });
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
