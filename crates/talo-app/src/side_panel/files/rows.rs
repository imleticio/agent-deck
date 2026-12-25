//! The lines of the tree and those that the search found, of which only those on screen are laid out and
//! drawn. A folder opens and closes with motion: what is under it goes down and up.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::ops::Range;
use std::time::{Duration, Instant};

use iced::advanced::svg::{Renderer as _, Svg};
use iced::advanced::text::{self, Paragraph as _, Renderer as _, Span};
use iced::advanced::widget::{Operation, Tree, tree};
use iced::advanced::{Clipboard, Layout, Renderer as _, Shell, Widget, layout, mouse, renderer};
use iced::{
    Color, Element, Event, Font, Length, Pixels, Point, Radians, Rectangle, Renderer, Size, Theme,
    border, window,
};

use super::tree::{Files, Found, Row};
use crate::file_icons;
use crate::icons::{self, Icon};
use crate::motion::{SHORT_FRAME, eased_out};
use crate::theme::{Palette, RADIUS_MD};
use crate::{medium, styles};

/// The height of a line.
pub(super) const ROW: f32 = 28.0;
const TEXT: f32 = 13.0;
/// Around the wash of a line, and inside it.
const OUT: f32 = 8.0;
const IN: f32 = 8.0;
/// How far a line is from those of the folder it is in, and the deepest one that is told apart.
const INDENT: f32 = 18.0;
const DEEPEST: u16 = 16;
const CHEVRON: f32 = 12.0;
/// The mark of a file that is not saved.
const DOT: f32 = 7.0;
/// The icon of a file goes where a folder has its chevron.
const ICON: f32 = 16.0;
/// Between them and the name.
const GAP: f32 = 6.0;

/// How long a folder takes to open.
const FOLD: Duration = Duration::from_millis(220);

type Paragraph = <Renderer as text::Renderer>::Paragraph;

/// What the lines are of.
pub(super) enum Source<'a> {
    Tree { files: &'a Files, rows: &'a [Row] },
    Found { files: &'a Files, found: &'a [Found] },
}

/// The last folder that was opened or closed: the `count` lines after `at` came or went.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Fold {
    /// Which time it is.
    pub(super) number: u64,
    pub(super) at: usize,
    pub(super) count: usize,
    pub(super) open: bool,
}

pub(super) struct Rows<'a, Message> {
    pub(super) palette: &'static Palette,
    pub(super) source: Source<'a>,
    /// Changes with the lines.
    pub(super) version: u64,
    pub(super) fold: Option<Fold>,
    pub(super) moves: bool,
    /// Where the keyboard is, and the file that is open, by their place in the tree.
    pub(super) marked: Option<u32>,
    pub(super) chosen: Option<u32>,
    /// The files with changes that are not saved.
    pub(super) unsaved: Vec<u32>,
    pub(super) on_press: Box<dyn Fn(usize) -> Message + 'a>,
}

/// A piece of the text of a line.
struct Piece {
    text: String,
    /// The search asked for it.
    hit: bool,
    dim: bool,
}

struct Drawn {
    pieces: Vec<Piece>,
    text: Paragraph,
    /// The width of the whole text, and the one it was cut to.
    whole: f32,
    room: f32,
    name: String,
    folder: Option<String>,
    node: u32,
    depth: u16,
    /// A folder, open or not.
    opens: Option<bool>,
}

/// A folder on its way.
struct Folding {
    fold: Fold,
    /// How much of what is in it is out, from what and to what.
    shown: f32,
    from: f32,
    to: f32,
    begins: bool,
    start: Option<Instant>,
    /// The lines that go away, as they were.
    leaving: BTreeMap<usize, Drawn>,
}

impl Folding {
    /// How much of the way it did.
    fn done(&self) -> f32 {
        if self.to == self.from { 1.0 } else { (self.shown - self.from) / (self.to - self.from) }
    }

    /// Goes on to `now`; whether it is still on its way.
    fn advance(&mut self, now: Instant) -> bool {
        if std::mem::take(&mut self.begins) {
            self.start = Some(now);
        }
        let Some(start) = self.start else {
            return false;
        };
        let passed = now.saturating_duration_since(start).as_secs_f32() / FOLD.as_secs_f32();
        self.shown = self.from + (self.to - self.from) * eased_out(passed.min(1.0));
        passed < 1.0
    }
}

#[derive(Default)]
struct State {
    version: Option<u64>,
    fold: Option<u64>,
    folding: Option<Folding>,
    drawn: RefCell<BTreeMap<usize, Drawn>>,
    hovered: Option<usize>,
    pressed: Option<usize>,
    /// What is on screen, from the top of the lines.
    seen: Rectangle,
}

/// Some of the lines, one after the other.
struct Run {
    rows: Range<usize>,
    /// How far they are from where they would be if nothing moved.
    down: f32,
    /// The last point where they are seen.
    end: f32,
}

impl State {
    fn runs(&self, count: usize) -> Vec<Run> {
        let Some(Folding { fold, shown, .. }) = &self.folding else {
            return vec![Run { rows: 0..count, down: 0.0, end: f32::INFINITY }];
        };
        let after = (fold.at + 1).min(count);
        let edge = after as f32 * ROW + shown;
        let inside = if fold.open { (after + fold.count).min(count) } else { after };
        vec![
            Run { rows: 0..after, down: 0.0, end: f32::INFINITY },
            Run { rows: after..inside, down: 0.0, end: edge },
            Run {
                rows: inside..count,
                down: shown - (inside - after) as f32 * ROW,
                end: f32::INFINITY,
            },
        ]
    }

    fn height(&self, count: usize) -> f32 {
        let last = self.runs(count).pop();
        count as f32 * ROW + last.map_or(0.0, |run| run.down)
    }

    /// The lines on screen, each with its top and where it is cut.
    fn on_screen(&self, count: usize) -> Vec<(usize, f32, f32)> {
        let (top, bottom) = (self.seen.y, self.seen.y + self.seen.height);
        let mut lines = Vec::new();
        for Run { rows, down, end } in self.runs(count) {
            let first = ((top - down) / ROW).floor().max(0.0) as usize;
            let last = ((bottom.min(end) - down) / ROW).ceil().max(0.0) as usize;
            let on_screen = first.max(rows.start)..last.min(rows.end);
            lines.extend(on_screen.map(|index| (index, index as f32 * ROW + down, end)));
        }
        lines
    }

    fn under(&self, count: usize, y: f32) -> Option<usize> {
        let mut lines = self.on_screen(count).into_iter();
        lines.find(|(_, top, end)| (*top..(top + ROW).min(*end)).contains(&y)).map(|(it, ..)| it)
    }

    /// The lines are others: a folder that opened or closed goes on its way.
    fn follow(&mut self, fold: Option<Fold>, version: u64, moves: bool) {
        if self.version != Some(version) {
            let first = self.version.replace(version).is_none();
            let before = std::mem::take(self.drawn.get_mut());
            let running = self.folding.take();
            self.pressed = None;
            self.hovered = None;
            if let Some(fold) = fold.filter(|fold| self.fold != Some(fold.number) && !first) {
                let whole = (fold.count as f32 * ROW).min(self.seen.height);
                let (from, to) = if fold.open { (0.0, whole) } else { (whole, 0.0) };
                let running = running.filter(|it| it.fold.at == fold.at);
                let from = running.map_or(from, |running| running.shown);
                let inside = fold.at + 1..fold.at + 1 + fold.count;
                let leaves = |index: &usize| !fold.open && inside.contains(index);
                self.folding = Some(Folding {
                    fold,
                    shown: from,
                    from,
                    to,
                    begins: true,
                    start: None,
                    leaving: before.into_iter().filter(|(index, _)| leaves(index)).collect(),
                });
            }
        }
        self.fold = fold.map(|fold| fold.number);
        if !moves {
            self.folding = None;
        }
    }
}

impl<Message> Rows<'_, Message> {
    fn files(&self) -> &Files {
        match &self.source {
            Source::Tree { files, .. } | Source::Found { files, .. } => files,
        }
    }

    fn count(&self) -> usize {
        match &self.source {
            Source::Tree { rows, .. } => rows.len(),
            Source::Found { found, .. } => found.len(),
        }
    }

    fn lay_out(&self, index: usize, room: f32) -> Drawn {
        let files = self.files();
        let (node, depth, opens, pieces) = match &self.source {
            Source::Tree { rows, .. } => {
                let row = rows[index];
                let there = files.node(row.node);
                let name = Piece { text: there.name().to_owned(), hit: false, dim: false };
                let opens = there.is_folder.then_some(row.open);
                (row.node, row.depth.min(DEEPEST), opens, vec![name])
            }
            Source::Found { found, .. } => {
                let Found { node, hits } = &found[index];
                (*node, 0, None, marked(files, *node, hits))
            }
        };
        let there = files.node(node);
        let folder = matches!(self.source, Source::Found { .. }) && !there.folder().is_empty();
        let text = self.paragraph(&pieces);
        let whole = text.min_width();
        Drawn {
            text,
            whole,
            room: f32::INFINITY,
            name: there.name().to_owned(),
            folder: folder.then(|| there.folder().to_owned()),
            pieces,
            node,
            depth,
            opens,
        }
        .cut(self, room)
    }

    fn paragraph(&self, pieces: &[Piece]) -> Paragraph {
        let p = self.palette;
        let dim = styles::mix(p.background, p.muted_foreground, 0.75);
        let spans: Vec<Span<'_, (), Font>> = pieces
            .iter()
            .map(|piece| {
                let span = Span::new(piece.text.as_str());
                match piece {
                    Piece { hit: true, .. } => span.color(p.foreground).font(medium()),
                    Piece { dim: true, .. } => span.color(dim),
                    _ => span,
                }
            })
            .collect();
        Paragraph::with_spans(text::Text {
            content: &spans,
            bounds: Size::new(f32::INFINITY, ROW),
            size: Pixels(TEXT),
            line_height: text::LineHeight::Absolute(Pixels(ROW)),
            font: Font::DEFAULT,
            align_x: text::Alignment::Default,
            align_y: iced::alignment::Vertical::Top,
            shaping: text::Shaping::Advanced,
            wrapping: text::Wrapping::None,
        })
    }

    /// Where the text of a line starts.
    fn text_at(&self, depth: u16) -> f32 {
        OUT + IN + f32::from(depth) * INDENT + ICON + GAP
    }

    /// Draws a line whose top is at `y`; its wash only if it is still there.
    fn draw_line(&self, renderer: &mut Renderer, state: &State, line: &Drawn, at: Place) {
        let p = self.palette;
        let Place { index, bounds, seen, turned } = at;
        let chosen = self.chosen == Some(line.node);
        let marked = self.marked == Some(line.node);
        let hovered = index.is_some() && state.hovered == index;
        let pressed = index.is_some() && state.pressed == index;
        let wash = match () {
            () if chosen => Some(1.0),
            () if pressed => Some(0.8),
            () if hovered || marked => Some(0.5),
            () => None,
        };
        if let Some(wash) = wash {
            let edge = if marked { styles::over(p.background, p.border) } else { Color::TRANSPARENT };
            let quad = renderer::Quad {
                bounds: Rectangle {
                    x: bounds.x + OUT,
                    y: bounds.y + 1.0,
                    width: (bounds.width - 2.0 * OUT).max(0.0),
                    height: ROW - 2.0,
                },
                border: border::rounded(RADIUS_MD).width(1).color(edge),
                ..renderer::Quad::default()
            };
            renderer.fill_quad(quad, styles::mix(p.background, p.sidebar_accent, wash));
        }
        let lit = chosen || hovered || pressed || marked;
        let quiet = match self.source {
            Source::Tree { .. } => styles::mix(p.background, p.foreground, 0.82),
            Source::Found { .. } => p.muted_foreground,
        };
        let color = if lit && matches!(self.source, Source::Tree { .. }) { p.foreground } else { quiet };
        let start = bounds.x + OUT + IN;
        let line_color = styles::mix(p.background, p.muted_foreground, 0.25);
        for depth in 0..line.depth {
            let x = start + f32::from(depth) * INDENT + (ICON / 2.0).floor();
            let guide = Rectangle { x, y: bounds.y, width: 1.0, height: ROW };
            if let Some(bounds) = guide.intersection(&seen) {
                renderer.fill_quad(renderer::Quad { bounds, ..renderer::Quad::default() }, line_color);
            }
        }
        let mut icon = |svg: Svg, size: f32| {
            let place = Rectangle {
                x: start + f32::from(line.depth) * INDENT + (ICON - size) / 2.0,
                y: bounds.y + (ROW - size) / 2.0,
                width: size,
                height: size,
            };
            renderer.draw_svg(svg, place, seen);
        };
        let text = bounds.x + self.text_at(line.depth);
        if line.opens.is_some() {
            let turn = Radians(turned * std::f32::consts::FRAC_PI_2);
            let chevron = Svg::new(icons::handle(Icon::ChevronRight));
            icon(chevron.color(p.muted_foreground).rotation(turn), CHEVRON);
        } else {
            icon(Svg::new(file_icons::handle(&line.name, p)), ICON);
        }
        renderer.fill_paragraph(&line.text, Point::new(text, bounds.y), color, seen);
        if self.unsaved.contains(&line.node) {
            let x = bounds.x + bounds.width - OUT - IN - DOT;
            let y = bounds.y + (ROW - DOT) / 2.0;
            let quad = renderer::Quad {
                bounds: Rectangle { x, y, width: DOT, height: DOT },
                border: border::rounded(DOT / 2.0),
                ..renderer::Quad::default()
            };
            renderer.fill_quad(quad, p.foreground);
        }
    }
}

/// Where a line is drawn.
struct Place {
    /// `None`: it is going away.
    index: Option<usize>,
    bounds: Rectangle,
    seen: Rectangle,
    /// How far its chevron points down, from 0 to 1.
    turned: f32,
}

impl Drawn {
    /// Its text with `…` at the end if it is wider than `room`.
    fn cut<Message>(mut self, rows: &Rows<'_, Message>, room: f32) -> Self {
        if room == self.room || (self.whole <= room && self.whole <= self.room) {
            return self;
        }
        self.room = room;
        if self.whole <= room {
            self.text = rows.paragraph(&self.pieces);
            return self;
        }
        let letters: usize = self.pieces.iter().map(|piece| piece.text.chars().count()).sum();
        let mut kept = (letters as f32 * room.max(0.0) / self.whole) as usize;
        loop {
            let mut left = kept;
            let mut pieces = Vec::new();
            for piece in &self.pieces {
                let text: String = piece.text.chars().take(left).collect();
                left -= text.chars().count();
                pieces.push(Piece { text, ..*piece });
                if left == 0 {
                    break;
                }
            }
            pieces.push(Piece { text: "…".into(), hit: false, dim: false });
            self.text = rows.paragraph(&pieces);
            if kept == 0 || self.text.min_width() <= room {
                return self;
            }
            kept -= 1;
        }
    }
}

/// The name of a file that was found and then its folder, with the letters that match.
fn marked(files: &Files, node: u32, hits: &[usize]) -> Vec<Piece> {
    let there = files.node(node);
    let name = there.path.chars().count() - there.name().chars().count();
    let mut pieces: Vec<Piece> = Vec::new();
    let add = |pieces: &mut Vec<Piece>, text: &str, from: usize, dim: bool| {
        for (index, letter) in text.chars().enumerate() {
            let hit = hits.binary_search(&(from + index)).is_ok();
            match pieces.last_mut() {
                Some(last) if last.hit == hit && last.dim == dim => last.text.push(letter),
                _ => pieces.push(Piece { text: letter.into(), hit, dim }),
            }
        }
    };
    add(&mut pieces, there.name(), name, false);
    if !there.folder().is_empty() {
        pieces.push(Piece { text: "   ".into(), hit: false, dim: true });
        add(&mut pieces, there.folder(), 0, true);
    }
    pieces
}

impl<Message> Widget<Message, Theme, Renderer> for Rows<'_, Message> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State {
            version: Some(self.version),
            fold: self.fold.map(|fold| fold.number),
            ..State::default()
        })
    }

    fn diff(&self, tree: &mut Tree) {
        tree.state.downcast_mut::<State>().follow(self.fold, self.version, self.moves);
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Shrink)
    }

    fn layout(&mut self, tree: &mut Tree, _: &Renderer, limits: &layout::Limits) -> layout::Node {
        let state = tree.state.downcast_ref::<State>();
        layout::Node::new(Size::new(limits.max().width, state.height(self.count())))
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
        let state = tree.state.downcast_ref::<State>();
        let drawn = state.drawn.borrow();
        for (index, top, end) in state.on_screen(self.count()) {
            let Some(line) = drawn.get(&index).filter(|_| end > top) else {
                continue;
            };
            let place = Rectangle {
                x: bounds.x + self.text_at(line.depth),
                y: bounds.y + top,
                width: line.whole.min(line.room),
                height: ROW.min(end - top),
            };
            operation.text(None, place, &line.name);
            if let Some(folder) = &line.folder {
                operation.text(None, place, folder);
            }
        }
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _: &Renderer,
        _: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        let state = tree.state.downcast_mut::<State>();
        let bounds = layout.bounds();
        if let Event::Window(window::Event::RedrawRequested(now)) = event {
            state.seen = Rectangle {
                y: viewport.y - bounds.y,
                x: 0.0,
                ..*viewport
            };
            if let Some(folding) = &mut state.folding {
                if folding.advance(*now) {
                    shell.request_redraw_at(*now + SHORT_FRAME);
                } else {
                    state.folding = None;
                }
                shell.invalidate_layout();
            }
            // What is on screen, also for who asks for it before it is drawn.
            let mut drawn = std::mem::take(state.drawn.get_mut());
            let shown = state.on_screen(self.count());
            let mut kept = BTreeMap::new();
            for (index, ..) in shown {
                let room = |depth| bounds.width - self.text_at(depth) - IN - OUT - DOT;
                let line = match drawn.remove(&index) {
                    Some(line) => {
                        let room = room(line.depth);
                        line.cut(self, room)
                    }
                    None => {
                        let line = self.lay_out(index, f32::INFINITY);
                        let room = room(line.depth);
                        line.cut(self, room)
                    }
                };
                kept.insert(index, line);
            }
            *state.drawn.get_mut() = kept;
        }
        let over = cursor.position_over(*viewport).filter(|at| bounds.contains(*at));
        let hovered = over.and_then(|at| state.under(self.count(), at.y - bounds.y));
        if state.hovered != hovered {
            state.hovered = hovered;
            shell.request_redraw();
        }
        match event {
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                state.pressed = hovered;
                if hovered.is_some() {
                    shell.request_redraw();
                    shell.capture_event();
                }
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                if let Some(pressed) = state.pressed.take() {
                    shell.request_redraw();
                    if hovered == Some(pressed) {
                        shell.publish((self.on_press)(pressed));
                        shell.capture_event();
                    }
                }
            }
            _ => {}
        }
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        _: Layout<'_>,
        _: mouse::Cursor,
        _: &Rectangle,
        _: &Renderer,
    ) -> mouse::Interaction {
        match tree.state.downcast_ref::<State>().hovered {
            Some(_) => mouse::Interaction::Pointer,
            None => mouse::Interaction::default(),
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
        let bounds = layout.bounds();
        let Some(seen) = bounds.intersection(viewport) else {
            return;
        };
        let state = tree.state.downcast_ref::<State>();
        let mut drawn = state.drawn.borrow_mut();
        let row = |top: f32| Rectangle { y: bounds.y + top, height: ROW, ..bounds };
        let folding = state.folding.as_ref();
        for (index, top, end) in state.on_screen(self.count()) {
            let line = drawn.entry(index).or_insert_with(|| self.lay_out(index, f32::INFINITY));
            let turned = match folding {
                Some(folding) if folding.fold.at == index && folding.fold.open => folding.done(),
                Some(folding) if folding.fold.at == index => 1.0 - folding.done(),
                _ => f32::from(u8::from(line.opens == Some(true))),
            };
            let at = |seen| Place { index: Some(index), bounds: row(top), seen, turned };
            if end.is_infinite() {
                self.draw_line(renderer, state, line, at(seen));
            } else if let Some(seen) = inside(seen, bounds.y + end) {
                renderer.with_layer(seen, |renderer| {
                    self.draw_line(renderer, state, line, at(seen));
                });
            }
        }
        let Some(folding) = folding else {
            return;
        };
        let end = (folding.fold.at + 1) as f32 * ROW + folding.shown;
        if let Some(seen) = inside(seen, bounds.y + end).filter(|_| !folding.leaving.is_empty()) {
            renderer.with_layer(seen, |renderer| {
                for (index, line) in &folding.leaving {
                    let bounds = row(*index as f32 * ROW);
                    let turned = f32::from(u8::from(line.opens == Some(true)));
                    self.draw_line(renderer, state, line, Place { index: None, bounds, seen, turned });
                }
            });
        }
    }
}

/// `seen` down to `end`.
fn inside(seen: Rectangle, end: f32) -> Option<Rectangle> {
    let height = seen.height.min(end - seen.y);
    (height >= 1.0).then_some(Rectangle { height, ..seen })
}

impl<'a, Message: 'a> From<Rows<'a, Message>> for Element<'a, Message> {
    fn from(rows: Rows<'a, Message>) -> Self {
        Element::new(rows)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seen(y: f32, height: f32) -> State {
        let seen = Rectangle { x: 0.0, y, width: 300.0, height };
        State { version: Some(1), seen, ..State::default() }
    }

    #[test]
    fn s5_only_the_lines_on_screen_are_drawn() {
        let state = seen(100.0 * ROW + 5.0, 200.0);
        let shown: Vec<_> = state.on_screen(50_000).iter().map(|(index, ..)| *index).collect();
        assert_eq!(shown, (100..108).collect::<Vec<_>>());
        assert_eq!(state.height(50_000), 50_000.0 * ROW);
        assert_eq!(state.under(50_000, 100.0 * ROW + 40.0), Some(101));
    }

    #[test]
    fn s5_what_is_under_a_folder_goes_down_as_it_opens_and_up_as_it_closes() {
        let mut state = seen(0.0, 400.0);
        let fold = |number, open| Some(Fold { number, at: 1, count: 3, open });
        // Four lines become seven.
        state.follow(fold(1, true), 2, true);
        let now = Instant::now();
        assert_eq!(state.height(7), 4.0 * ROW, "it begins as it was");
        assert!(state.folding.as_mut().unwrap().advance(now));
        assert!(state.folding.as_mut().unwrap().advance(now + FOLD / 4));
        let height = state.height(7);
        assert!(height > 4.0 * ROW && height < 7.0 * ROW, "{height}");
        // Closed on its way, it goes back from where it is.
        state.follow(fold(2, false), 3, true);
        assert_eq!(state.height(4), height);
        assert!(!{
            let folding = state.folding.as_mut().unwrap();
            folding.advance(now);
            folding.advance(now + FOLD)
        });
        assert_eq!(state.height(4), 4.0 * ROW);
        // With less motion, at once.
        state.follow(fold(3, true), 4, false);
        assert!(state.folding.is_none());
        // Other lines, without a folder that opens.
        state.follow(fold(3, true), 5, true);
        assert!(state.folding.is_none());
    }
}
