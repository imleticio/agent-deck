//! Lines of code of any length, of which only those on screen are laid out and drawn: the diff and the
//! files of the side panel. It goes alone inside a scrollable, that says what is on screen.

use std::cell::RefCell;
use std::collections::BTreeMap;

use iced::advanced::text::{self, Paragraph as _, Span};
use iced::advanced::widget::{Tree, tree};
use iced::advanced::{Clipboard, Layout, Renderer as _, Shell, Widget, layout, mouse, renderer};
use iced::border::Border;
use iced::{Color, Element, Event, Font, Length, Pixels, Point, Rectangle, Renderer, Size, Theme};

/// The height of a line.
pub const LINE: f32 = 20.0;
pub(crate) const TEXT: f32 = 12.5;
/// Around the text of a column and of a line.
const PAD: f32 = 10.0;
/// Lines laid out over and under those on screen.
const MARGIN: usize = 8;

type Paragraph = <Renderer as text::Renderer>::Paragraph;

/// A line as it is drawn.
#[derive(Debug, Clone, Default)]
pub struct Line {
    /// The columns before the text, such as its number: as many as [`Lines::columns`].
    pub columns: Vec<String>,
    /// The text, each part in its color. Without line breaks; tabs as spaces.
    pub text: Vec<(String, Color)>,
    /// Behind the whole line.
    pub background: Option<Color>,
    /// It has the mouse as a button: a click on it is told.
    pub button: bool,
}

/// The lines to draw. `index` goes from 0 to [`Lines::count`].
pub trait Lines {
    fn count(&self) -> usize;

    fn line(&self, index: usize) -> Line;

    /// The characters of each column before the text, for its width.
    fn columns(&self) -> Vec<usize>;

    /// The characters of the longest line, for the width of them all.
    fn longest(&self) -> usize;

    /// Changes when a line that was drawn would be drawn in another way.
    fn version(&self) -> u64;

    /// The line that stays at the top while `index` is the first one on screen, as the heading of its
    /// file.
    fn heading(&self, _index: usize) -> Option<usize> {
        None
    }
}

struct CodeView<'a, L, Message> {
    lines: L,
    on_press: Option<Box<dyn Fn(usize) -> Message + 'a>>,
    muted: Color,
    /// Behind the heading that stays.
    behind: Color,
}

/// A line laid out: its columns and its text.
struct Drawn {
    columns: Vec<Paragraph>,
    text: Paragraph,
    background: Option<Color>,
    button: bool,
}

#[derive(Default)]
struct State {
    version: Option<u64>,
    /// The width of a character.
    letter: f32,
    drawn: RefCell<BTreeMap<usize, Drawn>>,
    pressed: Option<usize>,
}

/// `lines`, whose columns are in `muted`, on `behind`; `on_press` gets the clicks on those that are
/// buttons.
pub fn code_view<'a, L, Message>(
    lines: L,
    muted: Color,
    behind: Color,
    on_press: Option<Box<dyn Fn(usize) -> Message + 'a>>,
) -> Element<'a, Message>
where
    L: Lines + 'a,
    Message: 'a,
{
    Element::new(CodeView { lines, on_press, muted, behind })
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

impl<L: Lines, Message> CodeView<'_, L, Message> {
    fn lay_out(&self, index: usize) -> Drawn {
        let line = self.lines.line(index);
        let columns = line.columns.iter();
        let columns = columns.map(|it| paragraph(&[Span::new(it.as_str()).color(self.muted)]));
        let spans: Vec<_> =
            line.text.iter().map(|(text, color)| Span::new(text.as_str()).color(*color)).collect();
        Drawn {
            columns: columns.collect(),
            text: paragraph(&spans),
            background: line.background,
            button: line.button,
        }
    }

    /// The lines from the top of `seen` to its end.
    fn on_screen(&self, bounds: Rectangle, seen: &Rectangle) -> std::ops::Range<usize> {
        let count = self.lines.count();
        let first = ((seen.y - bounds.y) / LINE).floor().max(0.0) as usize;
        let last = ((seen.y + seen.height - bounds.y) / LINE).ceil().max(0.0) as usize;
        first.min(count)..last.min(count)
    }

    /// The line under the mouse: the heading that stays covers those behind it.
    fn under(&self, bounds: Rectangle, seen: &Rectangle, cursor: mouse::Cursor) -> Option<usize> {
        // Also after the end of a short line: it is as wide as what is seen.
        let at = cursor.position_over(*seen).filter(|at| at.y >= bounds.y)?;
        let first = self.on_screen(bounds, seen).start;
        if at.y < seen.y + LINE
            && let Some(heading) = self.lines.heading(first)
        {
            return Some(heading);
        }
        let index = ((at.y - bounds.y) / LINE) as usize;
        (index < self.lines.count()).then_some(index)
    }

    fn button(&self, state: &State, index: usize) -> bool {
        self.on_press.is_some()
            && state.drawn.borrow().get(&index).is_some_and(|line| line.button)
    }
}

impl<L: Lines, Message> Widget<Message, Theme, Renderer> for CodeView<'_, L, Message> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::default())
    }

    fn diff(&self, tree: &mut Tree) {
        let state = tree.state.downcast_mut::<State>();
        let version = Some(self.lines.version());
        if state.version != version {
            state.version = version;
            state.pressed = None;
            state.drawn.borrow_mut().clear();
        }
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Shrink, Length::Shrink)
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        _renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let state = tree.state.downcast_mut::<State>();
        if state.letter == 0.0 {
            state.letter = paragraph(&[Span::new("0000000000")]).min_width() / 10.0;
        }
        let columns: f32 =
            self.lines.columns().iter().map(|it| *it as f32 * state.letter + PAD).sum();
        let width = columns + self.lines.longest() as f32 * state.letter + 2.0 * PAD;
        let height = self.lines.count() as f32 * LINE;
        layout::Node::new(Size::new(width.max(limits.min().width), height))
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _renderer: &Renderer,
        _clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        let state = tree.state.downcast_mut::<State>();
        let under = |state: &State| {
            let line = self.under(layout.bounds(), viewport, cursor)?;
            self.button(state, line).then_some(line)
        };
        match event {
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                state.pressed = under(state);
                if state.pressed.is_some() {
                    shell.capture_event();
                }
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                let pressed = state.pressed.take();
                if let (Some(pressed), Some(on_press)) = (pressed, &self.on_press)
                    && under(state) == Some(pressed)
                {
                    shell.publish(on_press(pressed));
                    shell.capture_event();
                }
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
        _renderer: &Renderer,
    ) -> mouse::Interaction {
        let state = tree.state.downcast_ref::<State>();
        match self.under(layout.bounds(), viewport, cursor) {
            Some(line) if self.button(state, line) => mouse::Interaction::Pointer,
            _ => mouse::Interaction::default(),
        }
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        _theme: &Theme,
        _style: &renderer::Style,
        layout: Layout<'_>,
        _cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let bounds = layout.bounds();
        let Some(seen) = bounds.intersection(viewport) else {
            return;
        };
        let seen = Rectangle { x: viewport.x, width: viewport.width, ..seen };
        let state = tree.state.downcast_ref::<State>();
        let shown = self.on_screen(bounds, &seen);
        let heading = self.lines.heading(shown.start);
        let mut drawn = state.drawn.borrow_mut();
        let kept = shown.start.saturating_sub(MARGIN)..shown.end + MARGIN;
        drawn.retain(|index, _| kept.contains(index) || Some(*index) == heading);
        for index in shown.clone().chain(heading) {
            drawn.entry(index).or_insert_with(|| self.lay_out(index));
        }
        let columns = self.lines.columns();
        let draw = |renderer: &mut Renderer, line: &Drawn, y: f32, behind: Option<Color>| {
            let place = Rectangle::new(Point::new(seen.x, y), Size::new(seen.width, LINE));
            for color in [behind, line.background].into_iter().flatten() {
                let quad = renderer::Quad {
                    bounds: place,
                    border: Border::default(),
                    ..renderer::Quad::default()
                };
                renderer.fill_quad(quad, color);
            }
            use text::Renderer as _;
            let mut x = bounds.x + PAD;
            for (column, letters) in line.columns.iter().zip(&columns) {
                let width = *letters as f32 * state.letter;
                // Against the end of its column, as numbers go.
                let start = x + width - column.min_width();
                renderer.fill_paragraph(column, Point::new(start, y), self.muted, seen);
                x += width + PAD;
            }
            renderer.fill_paragraph(&line.text, Point::new(x, y), self.muted, seen);
        };
        for index in shown {
            if let Some(line) = drawn.get(&index) {
                draw(renderer, line, bounds.y + index as f32 * LINE, None);
            }
        }
        if let Some(line) = heading.and_then(|heading| drawn.get(&heading)) {
            let top = Rectangle { height: LINE.min(seen.height), ..seen };
            renderer.with_layer(top, |renderer| draw(renderer, line, seen.y, Some(self.behind)));
        }
    }
}

/// How many characters wide a line is: some letters take the room of two.
pub(crate) fn width(line: &str) -> usize {
    line.chars().map(|letter| if letter < '\u{1100}' { 1 } else { 2 }).sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Numbers(usize);

    impl Lines for Numbers {
        fn count(&self) -> usize {
            self.0
        }

        fn line(&self, index: usize) -> Line {
            Line { text: vec![(index.to_string(), Color::WHITE)], ..Line::default() }
        }

        fn columns(&self) -> Vec<usize> {
            Vec::new()
        }

        fn longest(&self) -> usize {
            4
        }

        fn version(&self) -> u64 {
            0
        }

        fn heading(&self, index: usize) -> Option<usize> {
            (index >= 10).then_some(10)
        }
    }

    #[test]
    fn only_the_lines_on_screen_are_drawn_and_the_heading_covers_the_first_one() {
        let view: CodeView<'_, _, ()> = CodeView {
            lines: Numbers(5000),
            on_press: None,
            muted: Color::WHITE,
            behind: Color::BLACK,
        };
        let bounds = Rectangle::new(Point::new(0.0, 50.0), Size::new(80.0, 5000.0 * LINE));
        let seen = Rectangle::new(Point::new(0.0, 50.0 + 100.0 * LINE + 5.0), Size::new(300.0, 200.0));
        assert_eq!(view.on_screen(bounds, &seen), 100..111);
        let at = |x, y| {
            let cursor = mouse::Cursor::Available(Point::new(x, seen.y + y));
            view.under(bounds, &seen, cursor)
        };
        assert_eq!(at(5.0, 3.0), Some(10), "its heading");
        assert_eq!(at(290.0, LINE + 5.0), Some(101), "past the end of the text");
        assert_eq!(at(5.0, 500.0), None);
    }
}
