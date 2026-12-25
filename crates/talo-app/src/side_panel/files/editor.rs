//! The text of an open file on screen, where it is read and changed: numbered lines as wide as the panel,
//! those that do not fit go on below. Only what is on screen is laid out and drawn. It goes alone inside a
//! scrollable, and what is done in it is told, not done here.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::ops::Range;
use std::sync::Arc;
use std::time::{Duration, Instant};

use iced::advanced::input_method::{self, InputMethod};
use iced::advanced::text::{self, Paragraph as _, Renderer as _, Span};
use iced::advanced::widget::operation::Focusable;
use iced::advanced::widget::{Id, Operation, Tree, tree};
use iced::advanced::{Clipboard, Layout, Renderer as _, Shell, Widget, clipboard, layout, mouse, renderer};
use iced::keyboard::{self, key::Named};
use iced::{Color, Element, Event, Font, Length, Pixels, Point, Rectangle, Renderer, Size, Theme, window};
use unicode_segmentation::UnicodeSegmentation;

use super::code::{Code, Edit, Place, Reach};
use super::contents::Colors;
use crate::code_view::{LINE, TEXT};
use crate::styles;
use crate::theme::Palette;

/// Around the numbers, and after the text.
const PAD: f32 = 12.0;
/// The bar of the scroll goes over the end of the lines.
const BAR: f32 = 10.0;
const TAB: usize = 4;
/// The least columns of a line, however narrow it is.
const FEWEST: usize = 8;
const BLINK: Duration = Duration::from_millis(500);

type Paragraph = <Renderer as text::Renderer>::Paragraph;

/// What is done in it.
#[derive(Debug, Clone)]
pub enum Act {
    Edit(Edit),
    /// What is selected, to be copied; and deleted if it is `cut`.
    Copy { cut: bool },
    Save,
    /// The caret is out of what is seen by this much.
    Scroll(f32),
    /// Esc: it does not have the keyboard any more.
    Leave,
}

pub(super) struct Editor<'a, Message> {
    pub(super) id: Id,
    pub(super) palette: &'static Palette,
    pub(super) code: &'a Code,
    pub(super) colors: Option<Arc<Colors>>,
    /// Changes with the colors.
    pub(super) shade: u64,
    /// It can only be read and copied.
    pub(super) fixed: bool,
    /// What is said in the place of an empty text.
    pub(super) hint: &'static str,
    pub(super) on_act: Box<dyn Fn(Act) -> Message + 'a>,
}

/// A letter as it is drawn.
struct Cell<'a> {
    byte: usize,
    text: &'a str,
    width: usize,
}

impl Cell<'_> {
    /// What is drawn: neither a tab nor something that would break the line.
    fn drawn(&self) -> String {
        let breaks = |it: char| it.is_control() || matches!(it, '\u{2028}' | '\u{2029}');
        match self.text {
            "\t" => " ".repeat(self.width),
            text if text.contains(breaks) => " ".into(),
            text => text.to_owned(),
        }
    }
}

/// The letters of `line`, each with the columns it takes.
fn cells(line: &str) -> impl Iterator<Item = Cell<'_>> {
    let mut column = 0;
    line.grapheme_indices(true).map(move |(byte, text)| {
        let width = match text {
            "\t" => TAB - column % TAB,
            // Some letters take the room of two.
            _ if text.chars().any(|it| it >= '\u{1100}') => 2,
            _ => 1,
        };
        column += width;
        Cell { byte, text, width }
    })
}

/// Where each row of `line` starts, in `columns`: after a space if there is one.
fn rows(line: &str, columns: usize) -> Vec<usize> {
    let mut starts = vec![0];
    if line.len() <= columns && !line.contains('\t') {
        return starts;
    }
    let mut column = 0;
    // The start of the last word of the row, and the columns up to it.
    let mut word = None;
    for cell in cells(line) {
        if column + cell.width > columns && column > 0 {
            let (start, before) = word.take().unwrap_or((cell.byte, column));
            starts.push(start);
            column -= before;
        }
        column += cell.width;
        if cell.text.starts_with([' ', '\t']) {
            word = Some((cell.byte + cell.text.len(), column));
        }
    }
    starts
}

/// A part of a line that is seen together.
struct DrawnRow {
    bytes: Range<usize>,
    text: Paragraph,
}

struct Drawn {
    number: Paragraph,
    rows: Vec<DrawnRow>,
}

struct Focus {
    /// The caret did something last.
    since: Instant,
    now: Instant,
    in_window: bool,
}

#[derive(Default)]
struct State {
    /// The width of a letter.
    letter: f32,
    laid: Option<(u64, usize)>,
    /// How many rows are over each line, and in all.
    tops: Vec<u32>,
    drawn: RefCell<BTreeMap<usize, Drawn>>,
    drawn_as: Option<(u64, u64, usize)>,
    focus: Option<Focus>,
    click: Option<mouse::Click>,
    dragged: bool,
    /// Where up and down keep the caret.
    goal: Option<f32>,
    moved: Option<u64>,
    preedit: Option<input_method::Preedit>,
}

impl Focusable for State {
    fn is_focused(&self) -> bool {
        self.focus.is_some()
    }

    fn focus(&mut self) {
        let now = Instant::now();
        self.focus = Some(Focus { since: now, now, in_window: true });
    }

    fn unfocus(&mut self) {
        self.focus = None;
        self.dragged = false;
        self.preedit = None;
    }
}

impl State {
    /// The line that has the row `row`.
    fn line_at(&self, row: u32) -> usize {
        self.tops.partition_point(|top| *top <= row).saturating_sub(1).min(self.tops.len() - 2)
    }

    /// The lines from `top` to `bottom`.
    fn lines_in(&self, top: f32, bottom: f32) -> Range<usize> {
        let first = self.line_at((top / LINE).max(0.0) as u32);
        let last = self.line_at((bottom / LINE).max(0.0) as u32);
        first..last + 1
    }
}

fn paragraph(spans: &[Span<'_, (), Font>]) -> Paragraph {
    Paragraph::with_spans(text::Text {
        content: spans,
        bounds: Size::new(f32::INFINITY, LINE),
        size: Pixels(TEXT),
        line_height: text::LineHeight::Absolute(Pixels(LINE)),
        font: Font::MONOSPACE,
        align_x: text::Alignment::Default,
        align_y: iced::alignment::Vertical::Top,
        shaping: text::Shaping::Advanced,
        wrapping: text::Wrapping::None,
    })
}

/// The caret after a key that only this knows where goes.
enum Step {
    Up(usize),
    Down(usize),
    Start,
    End,
}

/// What a key does.
enum Does {
    Act(Act),
    Go(Step, bool),
    Paste,
}

fn does(event: &keyboard::Event, page: usize) -> Option<Does> {
    let keyboard::Event::KeyPressed { key, modified_key, physical_key, modifiers, text, .. } = event
    else {
        return None;
    };
    let edit = |edit| Some(Does::Act(Act::Edit(edit)));
    let selects = modifiers.shift();
    if modifiers.command() && !modifiers.alt() {
        match (key.to_latin(*physical_key).map(|it| it.to_ascii_lowercase()), selects) {
            (Some('c'), false) => return Some(Does::Act(Act::Copy { cut: false })),
            (Some('x'), false) => return Some(Does::Act(Act::Copy { cut: true })),
            (Some('v'), _) => return Some(Does::Paste),
            (Some('a'), false) => return edit(Edit::All),
            (Some('z'), false) => return edit(Edit::Undo),
            (Some('z'), true) => return edit(Edit::Redo),
            (Some('s'), false) => return Some(Does::Act(Act::Save)),
            _ => {}
        }
    }
    let reach = match () {
        () if modifiers.command() => Reach::Line,
        () if modifiers.alt() => Reach::Word,
        () => Reach::Letter,
    };
    if let keyboard::Key::Named(named) = key {
        let far = modifiers.command();
        return match named {
            Named::ArrowUp if far => edit(Edit::Left { reach: Reach::File, selects }),
            Named::ArrowDown if far => edit(Edit::Right { reach: Reach::File, selects }),
            Named::ArrowUp => Some(Does::Go(Step::Up(1), selects)),
            Named::ArrowDown => Some(Does::Go(Step::Down(1), selects)),
            Named::PageUp => Some(Does::Go(Step::Up(page), selects)),
            Named::PageDown => Some(Does::Go(Step::Down(page), selects)),
            Named::ArrowLeft if far => Some(Does::Go(Step::Start, selects)),
            Named::ArrowRight if far => Some(Does::Go(Step::End, selects)),
            Named::Home => Some(Does::Go(Step::Start, selects)),
            Named::End => Some(Does::Go(Step::End, selects)),
            Named::ArrowLeft => edit(Edit::Left { reach, selects }),
            Named::ArrowRight => edit(Edit::Right { reach, selects }),
            Named::Enter if !far => edit(Edit::Enter),
            Named::Tab if modifiers.is_empty() => edit(Edit::Indent),
            Named::Tab if *modifiers == keyboard::Modifiers::SHIFT => edit(Edit::Outdent),
            Named::Backspace => edit(Edit::Backspace(reach)),
            Named::Delete => edit(Edit::Delete(reach)),
            Named::Escape => Some(Does::Act(Act::Leave)),
            Named::Space if !far && !modifiers.control() => edit(Edit::Insert(" ".into())),
            _ => None,
        };
    }
    // Some keys only say what they are with Option or a dead key.
    if modifiers.command() || modifiers.control() || matches!(modified_key, keyboard::Key::Named(_)) {
        return None;
    }
    let text: String = text.as_ref()?.chars().filter(|it| !it.is_control()).collect();
    (!text.is_empty()).then_some(Does::Act(Act::Edit(Edit::Insert(text))))
}

impl<Message> Editor<'_, Message> {
    /// Where the text starts.
    fn start(&self, letter: f32) -> f32 {
        // As wide in a short file, so that the text does not start too near the edge.
        let digits = self.code.lines().len().to_string().len().max(3);
        PAD * 2.0 + digits as f32 * letter
    }

    fn lay_out(&self, index: usize, columns: usize) -> Drawn {
        let p = self.palette;
        let line = &self.code.lines()[index];
        let plain = styles::mix(p.background, p.foreground, 0.88);
        let colored = self.colors.as_ref().map_or(&[][..], |colors| colors.of(index));
        let starts = rows(line, columns);
        let ends = starts.iter().skip(1).copied().chain([line.len()]);
        let mut cells = cells(line).peekable();
        let mut parts = colored.iter().peekable();
        let rows = starts.iter().zip(ends).map(|(start, end)| {
            let mut pieces: Vec<(String, Color)> = Vec::new();
            while let Some(cell) = cells.next_if(|cell| cell.byte < end) {
                while parts.next_if(|(part, _)| part.end <= cell.byte).is_some() {}
                let part = parts.peek().filter(|(part, _)| part.contains(&cell.byte));
                let color = part.map_or(plain, |(_, color)| *color);
                match pieces.last_mut() {
                    Some((text, last)) if *last == color => text.push_str(&cell.drawn()),
                    _ => pieces.push((cell.drawn(), color)),
                }
            }
            let spans: Vec<_> =
                pieces.iter().map(|(text, color)| Span::new(text.as_str()).color(*color)).collect();
            DrawnRow { bytes: *start..end, text: paragraph(&spans) }
        });
        let rows = rows.collect();
        Drawn { number: paragraph(&[Span::new((index + 1).to_string())]), rows }
    }

    /// Lays out the lines that are missing from those between `top` and `bottom`.
    fn draw_lines(&self, state: &State, top: f32, bottom: f32) -> Range<usize> {
        let shown = state.lines_in(top, bottom);
        let columns = state.laid.map_or(FEWEST, |(_, columns)| columns);
        let mut drawn = state.drawn.borrow_mut();
        for index in shown.clone() {
            drawn.entry(index).or_insert_with(|| self.lay_out(index, columns));
        }
        shown
    }

    fn with_line<T>(&self, state: &State, index: usize, what: impl FnOnce(&Drawn) -> T) -> T {
        let columns = state.laid.map_or(FEWEST, |(_, columns)| columns);
        let mut drawn = state.drawn.borrow_mut();
        what(drawn.entry(index).or_insert_with(|| self.lay_out(index, columns)))
    }

    /// How far from the start of its row the byte `byte` of a line is drawn.
    fn along(&self, line: usize, row: &DrawnRow, byte: usize) -> f32 {
        let text = &self.code.lines()[line];
        let letters: usize = cells(text)
            .skip_while(|cell| cell.byte < row.bytes.start)
            .take_while(|cell| cell.byte < byte)
            .map(|cell| if cell.text == "\t" { cell.width } else { 1 })
            .sum();
        match letters {
            0 => 0.0,
            letters => row.text.grapheme_position(0, letters).map_or(0.0, |at| at.x),
        }
    }

    /// The row of `place` in its line, and how far it is from its start.
    fn spot(&self, state: &State, place: Place) -> (usize, f32) {
        self.with_line(state, place.line, |line| {
            let row = line.rows.partition_point(|row| row.bytes.start <= place.byte).max(1) - 1;
            (row, self.along(place.line, &line.rows[row], place.byte))
        })
    }

    /// The place `x` from the start of the text and `y` from the top.
    fn at(&self, state: &State, x: f32, y: f32) -> Place {
        let all = state.tops.last().copied().unwrap_or(1).max(1);
        let row = ((y / LINE).max(0.0) as u32).min(all - 1);
        let line = state.line_at(row);
        self.with_line(state, line, |drawn| {
            let index = ((row - state.tops[line]) as usize).min(drawn.rows.len() - 1);
            let row = &drawn.rows[index];
            let text = &self.code.lines()[line];
            let mut letters = 0;
            let mut from = 0.0;
            let mut last = row.bytes.start;
            let inside = cells(text)
                .skip_while(|cell| cell.byte < row.bytes.start)
                .take_while(|cell| cell.byte < row.bytes.end);
            for cell in inside {
                letters += if cell.text == "\t" { cell.width } else { 1 };
                let to = row.text.grapheme_position(0, letters).map_or(from, |at| at.x);
                last = cell.byte;
                if x < (from + to) / 2.0 {
                    return Place { line, byte: cell.byte };
                }
                from = to;
            }
            // The end of a row that goes on is the start of the next one.
            let goes_on = index + 1 < drawn.rows.len();
            Place { line, byte: if goes_on { last } else { row.bytes.end } }
        })
    }

    /// Where the caret goes.
    fn step(&self, state: &mut State, step: &Step) -> Edit {
        let caret = self.code.caret();
        let (row, x) = self.spot(state, caret);
        let y = (state.tops[caret.line] as usize + row) as f32 * LINE + LINE / 2.0;
        let (x, y) = match step {
            Step::Start => (0.0, y),
            Step::End => (f32::INFINITY, y),
            Step::Up(count) | Step::Down(count) => {
                let x = *state.goal.get_or_insert(x);
                let by = *count as f32 * LINE;
                let y = if matches!(step, Step::Up(_)) { y - by } else { y + by };
                let all = state.tops.last().copied().unwrap_or(1) as f32 * LINE;
                match y {
                    // Past the first line and the last one, to their ends.
                    _ if y < 0.0 => return Edit::To { place: Place::default(), selects: false },
                    _ if y > all => (f32::INFINITY, all - 1.0),
                    _ => (x, y),
                }
            }
        };
        Edit::To { place: self.at(state, x, y), selects: false }
    }

    fn place_under(&self, state: &State, bounds: Rectangle, at: Point) -> Place {
        self.at(state, at.x - bounds.x - self.start(state.letter), at.y - bounds.y)
    }
}

impl<Message> Widget<Message, Theme, Renderer> for Editor<'_, Message> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State { moved: Some(self.code.moved()), ..State::default() })
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Shrink)
    }

    fn layout(&mut self, tree: &mut Tree, _: &Renderer, limits: &layout::Limits) -> layout::Node {
        let state = tree.state.downcast_mut::<State>();
        if state.letter == 0.0 {
            state.letter = paragraph(&[Span::new("0000000000")]).min_width() / 10.0;
        }
        let width = limits.max().width;
        let room = width - self.start(state.letter) - BAR;
        let columns = ((room / state.letter).max(0.0) as usize).max(FEWEST);
        let laid = Some((self.code.version(), columns));
        if state.laid != laid {
            state.laid = laid;
            state.tops.clear();
            state.tops.push(0);
            let mut top = 0;
            for line in self.code.lines() {
                top += rows(line, columns).len() as u32;
                state.tops.push(top);
            }
        }
        let drawn_as = Some((self.code.version(), self.shade, columns));
        if state.drawn_as != drawn_as {
            state.drawn_as = drawn_as;
            state.drawn.get_mut().clear();
        }
        let rows = state.tops.last().copied().unwrap_or(1);
        layout::Node::new(Size::new(width, rows as f32 * LINE + PAD))
    }

    /// Its lines are texts, as if each was a widget.
    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        _: &Renderer,
        operation: &mut dyn Operation,
    ) {
        let bounds = layout.bounds();
        let state = tree.state.downcast_mut::<State>();
        operation.focusable(Some(&self.id), bounds, state);
        let start = self.start(state.letter);
        if self.code.is_empty() {
            operation.text(None, bounds, self.hint);
        }
        for (index, drawn) in state.drawn.borrow().iter() {
            let place = Rectangle {
                x: bounds.x + start,
                y: bounds.y + state.tops[*index] as f32 * LINE,
                width: bounds.width - start,
                height: drawn.rows.len() as f32 * LINE,
            };
            operation.text(None, place, &self.code.lines()[*index]);
        }
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _: &Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        let bounds = layout.bounds();
        let state = tree.state.downcast_mut::<State>();
        match event {
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                // Also under the last line.
                let Some(at) = cursor.position_over(*viewport) else {
                    state.unfocus();
                    return;
                };
                let click = mouse::Click::new(at, mouse::Button::Left, state.click);
                let place = self.place_under(state, bounds, at);
                let selects = false;
                let edit = match click.kind() {
                    mouse::click::Kind::Single => Edit::To { place, selects },
                    mouse::click::Kind::Double => Edit::Word(place),
                    mouse::click::Kind::Triple => Edit::Line(place),
                };
                state.dragged = click.kind() == mouse::click::Kind::Single;
                state.click = Some(click);
                state.goal = None;
                state.focus();
                shell.publish((self.on_act)(Act::Edit(edit)));
                shell.capture_event();
                shell.request_redraw();
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => state.dragged = false,
            Event::Mouse(mouse::Event::CursorMoved { .. }) if state.dragged => {
                if let Some(at) = cursor.land().position() {
                    let place = self.place_under(state, bounds, at);
                    if place != self.code.caret() {
                        shell.publish((self.on_act)(Act::Edit(Edit::To { place, selects: true })));
                    }
                }
            }
            Event::Keyboard(event) if state.focus.is_some() => {
                let page = (viewport.height / LINE) as usize;
                let Some(does) = does(event, page.saturating_sub(1).max(1)) else {
                    return;
                };
                let goal = state.goal.take();
                let act = match does {
                    Does::Go(step, selects) => {
                        if matches!(step, Step::Up(_) | Step::Down(_)) {
                            state.goal = goal;
                        }
                        match self.step(state, &step) {
                            Edit::To { place, .. } => Act::Edit(Edit::To { place, selects }),
                            edit => Act::Edit(edit),
                        }
                    }
                    Does::Paste => match clipboard.read(clipboard::Kind::Standard) {
                        Some(text) => Act::Edit(Edit::Insert(text)),
                        None => return shell.capture_event(),
                    },
                    Does::Act(act) => act,
                };
                if matches!(act, Act::Leave) {
                    state.unfocus();
                }
                if let Some(focus) = &mut state.focus {
                    focus.since = Instant::now();
                }
                shell.publish((self.on_act)(act));
                shell.capture_event();
                shell.request_redraw();
            }
            Event::InputMethod(event) if state.focus.is_some() => match event {
                input_method::Event::Opened => state.preedit = Some(input_method::Preedit::new()),
                input_method::Event::Closed => state.preedit = None,
                input_method::Event::Preedit(content, selection) => {
                    state.preedit = Some(input_method::Preedit {
                        content: content.clone(),
                        selection: selection.clone(),
                        text_size: Some(Pixels(TEXT)),
                    });
                    shell.request_redraw();
                }
                input_method::Event::Commit(text) => {
                    shell.publish((self.on_act)(Act::Edit(Edit::Insert(text.clone()))));
                    shell.capture_event();
                }
            },
            Event::Window(window::Event::Unfocused) => {
                if let Some(focus) = &mut state.focus {
                    focus.in_window = false;
                }
            }
            Event::Window(window::Event::Focused) => {
                if let Some(focus) = &mut state.focus {
                    let now = Instant::now();
                    *focus = Focus { since: now, now, in_window: true };
                    shell.request_redraw();
                }
            }
            Event::Window(window::Event::RedrawRequested(now)) => {
                let top = viewport.y - bounds.y;
                let shown = self.draw_lines(state, top, top + viewport.height);
                state.drawn.get_mut().retain(|index, _| shown.contains(index));

                let caret = self.code.caret();
                let moved = state.moved.replace(self.code.moved()) != Some(self.code.moved());
                if moved && let Some(focus) = &mut state.focus {
                    focus.since = *now;
                }
                if !moved && state.focus.is_none() {
                    return;
                }
                let (row, x) = self.spot(state, caret);
                let y = (state.tops[caret.line] as usize + row) as f32 * LINE;
                if moved {
                    let out = match () {
                        () if y < top => y - top,
                        () if y + LINE > top + viewport.height => y + LINE - top - viewport.height,
                        () => 0.0,
                    };
                    if out != 0.0 {
                        shell.publish((self.on_act)(Act::Scroll(out)));
                    }
                }
                let Some(focus) = state.focus.as_mut().filter(|focus| focus.in_window) else {
                    return;
                };
                focus.now = *now;
                if self.fixed {
                    return;
                }
                let passed = now.saturating_duration_since(focus.since).as_millis();
                let left = BLINK.as_millis() - passed % BLINK.as_millis();
                shell.request_redraw_at(*now + Duration::from_millis(left as u64));
                let place = Point::new(bounds.x + self.start(state.letter) + x, bounds.y + y);
                shell.request_input_method(&InputMethod::Enabled {
                    cursor: Rectangle::new(place, Size::new(1.0, LINE)),
                    purpose: input_method::Purpose::Normal,
                    preedit: state.preedit.as_ref().map(input_method::Preedit::as_ref),
                });
            }
            _ => {}
        }
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        _: &Renderer,
    ) -> mouse::Interaction {
        let state = tree.state.downcast_ref::<State>();
        let start = layout.bounds().x + self.start(state.letter);
        match cursor.position_over(*viewport) {
            Some(at) if at.x >= start - PAD / 2.0 => mouse::Interaction::Text,
            _ => mouse::Interaction::default(),
        }
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        _: &Theme,
        _: &renderer::Style,
        layout: Layout<'_>,
        _: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let p = self.palette;
        let bounds = layout.bounds();
        let Some(seen) = bounds.intersection(viewport) else {
            return;
        };
        let state = tree.state.downcast_ref::<State>();
        let top = seen.y - bounds.y;
        let shown = self.draw_lines(state, top, top + seen.height);
        let drawn = state.drawn.borrow();
        let start = bounds.x + self.start(state.letter);
        let fill = |renderer: &mut Renderer, bounds: Rectangle, color: Color| {
            if let Some(bounds) = bounds.intersection(&seen) {
                renderer.fill_quad(renderer::Quad { bounds, ..renderer::Quad::default() }, color);
            }
        };
        let selected = self.code.selected();
        let caret = self.code.caret();
        let has_it = state.focus.is_some();
        let quiet = styles::mix(p.background, p.muted_foreground, 0.6);
        for index in shown {
            let Some(line) = drawn.get(&index) else {
                continue;
            };
            let y = bounds.y + state.tops[index] as f32 * LINE;
            let current = has_it && index == caret.line;
            if current && selected.is_none() {
                let height = line.rows.len() as f32 * LINE;
                let wash = Rectangle { y, height, ..bounds };
                fill(renderer, wash, styles::mix(p.background, p.foreground, 0.05));
            }
            let number = Point::new(start - PAD - line.number.min_width(), y);
            let color = if current { p.foreground } else { quiet };
            renderer.fill_paragraph(&line.number, number, color, seen);
            for (at, row) in line.rows.iter().enumerate() {
                let y = y + at as f32 * LINE;
                if let Some((from, to)) = selected
                    && (from.line..=to.line).contains(&index)
                {
                    let first = if from.line == index { from.byte } else { 0 };
                    let last = if to.line == index { to.byte } else { usize::MAX };
                    if first <= row.bytes.end && last > row.bytes.start {
                        let from = self.along(index, row, first.max(row.bytes.start));
                        let to = self.along(index, row, last.min(row.bytes.end));
                        // The end of the line is selected too.
                        let ends = last == usize::MAX && at + 1 == line.rows.len();
                        let width = to - from + if ends { state.letter } else { 0.0 };
                        let place = Rectangle { x: start + from, y, width, height: LINE };
                        let strength = if has_it { 0.35 } else { 0.2 };
                        fill(renderer, place, styles::mix(p.background, p.ring, strength));
                    }
                }
                renderer.fill_paragraph(&row.text, Point::new(start, y), p.foreground, seen);
            }
        }
        if self.code.is_empty() {
            let hint = paragraph(&[Span::new(self.hint)]);
            renderer.fill_paragraph(&hint, Point::new(start, bounds.y), quiet, seen);
        }
        let blinks = state.focus.as_ref().filter(|focus| focus.in_window && !self.fixed);
        let is_seen = blinks.is_some_and(|focus| {
            let passed = focus.now.saturating_duration_since(focus.since).as_millis();
            (passed / BLINK.as_millis()).is_multiple_of(2)
        });
        if is_seen && let Some(line) = drawn.get(&caret.line) {
            let row = line.rows.partition_point(|row| row.bytes.start <= caret.byte).max(1) - 1;
            let x = start + self.along(caret.line, &line.rows[row], caret.byte);
            let y = bounds.y + (state.tops[caret.line] as usize + row) as f32 * LINE;
            let place = Rectangle { x: x.round() - 1.0, y: y + 2.0, width: 2.0, height: LINE - 4.0 };
            fill(renderer, place, p.link);
        }
    }
}

impl<'a, Message: 'a> From<Editor<'a, Message>> for Element<'a, Message> {
    fn from(editor: Editor<'a, Message>) -> Self {
        Element::new(editor)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wrapped(line: &str, columns: usize) -> Vec<&str> {
        let starts = rows(line, columns);
        let ends = starts.iter().skip(1).copied().chain([line.len()]);
        starts.iter().zip(ends).map(|(start, end)| &line[*start..end]).collect()
    }

    #[test]
    fn s17_a_long_line_goes_on_below_after_a_space_if_there_is_one() {
        assert_eq!(wrapped("", 8), [""]);
        assert_eq!(wrapped("12345678", 8), ["12345678"]);
        assert_eq!(wrapped("one two three", 8), ["one two ", "three"]);
        assert_eq!(wrapped("1234567890ab cd", 8), ["12345678", "90ab cd"]);
        assert_eq!(wrapped("a 1234567890", 8), ["a ", "12345678", "90"]);
        assert_eq!(wrapped("\t\tabc", 8), ["\t\t", "abc"], "a tab takes its room");
        assert_eq!(wrapped("日本語日本語", 8), ["日本語日", "本語"]);
        assert_eq!(wrapped("👩‍👩‍👧👩‍👩‍👧", 3), ["👩‍👩‍👧", "👩‍👩‍👧"], "never in the middle of a letter");
        let long = "word ".repeat(2000);
        assert_eq!(wrapped(&long, 60).concat(), long, "nothing is lost");
    }

    #[test]
    fn s17_finds_the_line_of_a_row() {
        // Of one row, three and one.
        let state = State { tops: vec![0, 1, 4, 5], ..State::default() };
        let lines: Vec<_> = (0..7).map(|row| state.line_at(row)).collect();
        assert_eq!(lines, [0, 1, 1, 1, 2, 2, 2]);
        assert_eq!(state.lines_in(LINE * 2.5, LINE * 4.5), 1..3);
    }
}
