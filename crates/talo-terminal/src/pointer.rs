//! The mouse on the grid (HU #45): what a program that asked for the mouse receives, or the
//! selection it makes. The bytes come from libghostty-vt's mouse encoder and the selection
//! (clicks, words, lines, autoscroll) from its selection gesture; this only chooses between the
//! two and translates types and positions.

use std::time::{Duration, Instant};

use ghostty_vt::mouse::{self as vt, Position};
use ghostty_vt::selection::Selection;
use ghostty_vt::selection::gesture::{
    AutoscrollTickEvent, DragEvent, Geometry, Gesture, PressEvent, ReleaseEvent,
};
use ghostty_vt::terminal::{Mode, Point as GridPoint, PointCoordinate};
use ghostty_vt::{Error, Terminal};
use iced::keyboard::Modifiers;
use iced::mouse::Button;
use iced::{Point, Size};

use crate::keys;
use crate::render::CellSize;

/// Clicks further apart than this start over (macOS's default double-click time).
const REPEAT_INTERVAL: Duration = Duration::from_millis(500);

/// A mouse event on a terminal.
#[derive(Debug, Clone, Copy)]
pub struct MouseInput {
    pub action: MouseAction,
    /// Points from the widget's top left corner; a drag can leave the widget.
    pub at: Point,
    pub modifiers: Modifiers,
    pub time: Instant,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MouseAction {
    Press(Button),
    Release(Button),
    Move,
}

/// How the grid is drawn, to find the cell of a position.
#[derive(Debug, Clone, Copy)]
pub struct Surface {
    pub cols: u16,
    pub rows: u16,
    /// Physical pixels at `scale`. The width can have a fraction.
    pub cell: CellSize,
    pub scale: f32,
    /// The widget, in logical points.
    pub size: Size,
}

/// libghostty-vt wants whole pixels per cell, but cells are drawn with a fractional width. So it
/// gets positions on a grid stretched to whole-pixel cells: same cell, same place inside it.
struct Pixels {
    cell_width: u32,
    cell_height: u32,
    width: u32,
    height: u32,
    stretch: (f32, f32),
}

impl Pixels {
    fn new(surface: &Surface) -> Pixels {
        let cell_width = (surface.cell.width.round() as u32).max(1);
        let cell_height = (surface.cell.height.round() as u32).max(1);
        let stretch = (
            surface.scale * cell_width as f32 / surface.cell.width,
            surface.scale * cell_height as f32 / surface.cell.height,
        );
        Pixels {
            cell_width,
            cell_height,
            width: ((surface.size.width * stretch.0) as u32).max(surface.cols as u32 * cell_width),
            height: ((surface.size.height * stretch.1) as u32)
                .max(surface.rows as u32 * cell_height),
            stretch,
        }
    }

    fn position(&self, at: Point) -> (f32, f32) {
        (at.x * self.stretch.0, at.y * self.stretch.1)
    }

    fn geometry(&self, surface: &Surface) -> Geometry {
        Geometry {
            columns: surface.cols as u32,
            cell_width: self.cell_width,
            padding_left: 0,
            screen_height: self.height,
        }
    }

    /// The nearest cell of the viewport.
    fn cell(&self, at: Point, surface: &Surface) -> PointCoordinate {
        let (x, y) = self.position(at);
        // `as` turns a negative number into 0.
        let nearest =
            |v: f32, cell: u32, count: u16| ((v / cell as f32) as u32).min(count.max(1) as u32 - 1);
        PointCoordinate {
            x: nearest(x, self.cell_width, surface.cols) as u16,
            y: nearest(y, self.cell_height, surface.rows),
        }
    }
}

pub struct Pointer {
    gesture: Gesture,
    press: PressEvent,
    drag: DragEvent,
    tick: AutoscrollTickEvent,
    release: ReleaseEvent,
    encoder: vt::Encoder,
    event: vt::Event,
    /// The cell of the last event encoded. The encoder has its own, but setting its options (the
    /// program can change them at any time) forgets it.
    last_cell: Option<PointCoordinate>,
    /// Press times are counted from here.
    start: Instant,
    /// The left button is making a selection.
    selecting: bool,
    /// Buttons whose press went to the program: it gets their moves and release too.
    reported: Vec<Button>,
}

impl Pointer {
    pub fn new() -> Result<Pointer, Error> {
        Ok(Pointer {
            gesture: Gesture::new()?,
            press: PressEvent::new()?,
            drag: DragEvent::new()?,
            tick: AutoscrollTickEvent::new()?,
            release: ReleaseEvent::new()?,
            encoder: vt::Encoder::new()?,
            event: vt::Event::new()?,
            last_cell: None,
            start: Instant::now(),
            selecting: false,
            reported: Vec::new(),
        })
    }

    pub fn is_selecting(&self) -> bool {
        self.selecting
    }

    /// Handles a mouse event and returns the bytes for the program. With `live` false nobody
    /// reads them, so the mouse only selects. Shift selects also in a program with the mouse; who
    /// gets a button's press gets the rest of its drag, whatever Shift does meanwhile.
    pub fn handle(
        &mut self,
        terminal: &Terminal,
        input: &MouseInput,
        surface: &Surface,
        live: bool,
    ) -> Result<Vec<u8>, Error> {
        let program = live && terminal.is_mouse_tracking()?;
        match input.action {
            MouseAction::Press(button) => {
                if program && !input.modifiers.shift() {
                    if button == Button::Left {
                        // A selection whose release was lost (the widget went away) ends too.
                        self.selecting = false;
                        terminal.set_selection(None)?;
                    }
                    if !self.reported.contains(&button) {
                        self.reported.push(button);
                    }
                    return self.encode(terminal, vt::Action::Press, to_vt(button), input, surface);
                }
                if button == Button::Left {
                    self.selecting = true;
                    self.start_selection(terminal, input, surface)?;
                }
            }
            MouseAction::Move if self.selecting => {
                self.extend_selection(terminal, input, surface)?
            }
            MouseAction::Move => {
                let held = self.reported.first().copied();
                if program && (held.is_some() || !input.modifiers.shift()) {
                    let button = held.and_then(to_vt);
                    return self.encode(terminal, vt::Action::Motion, button, input, surface);
                }
            }
            MouseAction::Release(Button::Left) if self.selecting => {
                self.selecting = false;
                let cell = Pixels::new(surface).cell(input.at, surface);
                let cell = terminal.grid_ref(GridPoint::Viewport(cell))?;
                self.release
                    .apply(&mut self.gesture, terminal, Some(cell))?;
            }
            MouseAction::Release(button) => {
                if let Some(i) = self.reported.iter().position(|&b| b == button) {
                    self.reported.remove(i);
                    if program {
                        return self.encode(
                            terminal,
                            vt::Action::Release,
                            to_vt(button),
                            input,
                            surface,
                        );
                    }
                }
            }
        }
        Ok(Vec::new())
    }

    /// `notches` wheel steps for the program (negative: up), as presses of buttons 4 and 5.
    pub fn wheel(
        &mut self,
        terminal: &Terminal,
        notches: isize,
        input: &MouseInput,
        surface: &Surface,
    ) -> Result<Vec<u8>, Error> {
        let button = if notches < 0 {
            vt::Button::Four
        } else {
            vt::Button::Five
        };
        let mut bytes = Vec::new();
        for _ in 0..notches.unsigned_abs() {
            bytes.extend(self.encode(terminal, vt::Action::Press, Some(button), input, surface)?);
        }
        Ok(bytes)
    }

    /// While a drag is past the top or bottom edge: scrolls one row that way and extends the
    /// selection to it.
    pub fn autoscroll(
        &mut self,
        terminal: &Terminal,
        at: Point,
        surface: &Surface,
    ) -> Result<(), Error> {
        if !self.selecting {
            return Ok(());
        }
        let pixels = Pixels::new(surface);
        let (x, y) = pixels.position(at);
        self.tick.set_position(x as f64, y as f64)?;
        let selection = self.tick.apply(
            &mut self.gesture,
            terminal,
            pixels.cell(at, surface),
            pixels.geometry(surface),
        )?;
        select(terminal, selection)
    }

    fn start_selection(
        &mut self,
        terminal: &Terminal,
        input: &MouseInput,
        surface: &Surface,
    ) -> Result<(), Error> {
        let pixels = Pixels::new(surface);
        let (x, y) = pixels.position(input.at);
        self.press
            .set_position(x as f64, y as f64)?
            .set_time(input.time.saturating_duration_since(self.start))?
            .set_repeat_interval(REPEAT_INTERVAL)?
            .set_repeat_distance(pixels.cell_width as f64)?;
        let cell = terminal.grid_ref(GridPoint::Viewport(pixels.cell(input.at, surface)))?;
        let selection = self.press.apply(&mut self.gesture, terminal, cell)?;
        select(terminal, selection)
    }

    fn extend_selection(
        &mut self,
        terminal: &Terminal,
        input: &MouseInput,
        surface: &Surface,
    ) -> Result<(), Error> {
        let pixels = Pixels::new(surface);
        let (x, y) = pixels.position(input.at);
        self.drag.set_position(x as f64, y as f64)?;
        let cell = terminal.grid_ref(GridPoint::Viewport(pixels.cell(input.at, surface)))?;
        let geometry = pixels.geometry(surface);
        let selection = self
            .drag
            .apply(&mut self.gesture, terminal, cell, geometry)?;
        select(terminal, selection)
    }

    /// The bytes of one event in the modes the program set; empty when it did not ask for it.
    fn encode(
        &mut self,
        terminal: &Terminal,
        action: vt::Action,
        button: Option<vt::Button>,
        input: &MouseInput,
        surface: &Surface,
    ) -> Result<Vec<u8>, Error> {
        let pixels = Pixels::new(surface);
        let cell = Some(pixels.cell(input.at, surface));
        // A move is one event per cell, unless the program asked for pixels.
        if action == vt::Action::Motion
            && self.last_cell == cell
            && !terminal.mode(Mode::SGR_PIXELS_MOUSE)?
        {
            return Ok(Vec::new());
        }
        self.last_cell = cell;
        let (x, y) = pixels.position(input.at);
        let size = vt::EncoderSize {
            screen_width: pixels.width,
            screen_height: pixels.height,
            cell_width: pixels.cell_width,
            cell_height: pixels.cell_height,
            padding_top: 0,
            padding_bottom: 0,
            padding_right: 0,
            padding_left: 0,
        };
        self.encoder
            .set_options_from_terminal(terminal)
            .set_any_button_pressed(!self.reported.is_empty())
            .set_size(size);
        self.event
            .set_action(action)
            .set_button(button)
            .set_mods(keys::mods(input.modifiers))
            .set_position(Position { x, y });
        let mut bytes = Vec::new();
        self.encoder.encode_to_vec(&self.event, &mut bytes)?;
        Ok(bytes)
    }
}

/// Makes `selection` the terminal's, or removes it.
fn select(terminal: &Terminal, selection: Option<Selection<'_>>) -> Result<(), Error> {
    terminal.set_selection(selection.as_ref()).map(drop)
}

/// `None` for the side buttons: programs are not told about them.
fn to_vt(button: Button) -> Option<vt::Button> {
    match button {
        Button::Left => Some(vt::Button::Left),
        Button::Middle => Some(vt::Button::Middle),
        Button::Right => Some(vt::Button::Right),
        Button::Back | Button::Forward | Button::Other(_) => None,
    }
}
