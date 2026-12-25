//! `+2,072 −132`: how many lines were added and removed. The numbers go to the new ones little by little.

use iced::advanced::text::{self, Paragraph as _, Renderer as _};
use iced::advanced::widget::{Operation, Tree, tree};
use iced::advanced::{Clipboard, Layout, Shell, Widget, layout, mouse, renderer};
use iced::advanced::graphics::text::Paragraph;
use iced::{Color, Element, Event, Font, Length, Rectangle, Renderer, Size, Theme, Vector, window};

use crate::motion::SHORT_FRAME;
use crate::split::Slide;

const SIZE: f32 = 12.0;
/// Between both.
const GAP: f32 = 7.0;

/// Both numbers of the folder `of`, as shown.
pub fn labels(added: u64, removed: u64) -> [String; 2] {
    [format!("+{}", grouped(added)), format!("−{}", grouped(removed))]
}

/// `2,072`.
fn grouped(number: u64) -> String {
    let digits = number.to_string();
    let mut grouped = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            grouped.push(',');
        }
        grouped.push(digit);
    }
    grouped
}

/// How wide they are.
pub(super) fn width(added: u64, removed: u64) -> f32 {
    let [added, removed] = labels(added, removed);
    measure(&added).width + GAP + measure(&removed).width
}

fn written<T>(content: T, bounds: Size) -> text::Text<T> {
    text::Text {
        content,
        bounds,
        size: SIZE.into(),
        line_height: text::LineHeight::default(),
        font: Font::MONOSPACE,
        align_x: text::Alignment::Default,
        align_y: iced::alignment::Vertical::Top,
        shaping: text::Shaping::default(),
        wrapping: text::Wrapping::None,
    }
}

fn measure(content: &str) -> Size {
    let size = Paragraph::with_text(written(content, Size::INFINITE)).min_bounds();
    Size::new(size.width.ceil(), size.height)
}

struct Counts<'a> {
    of: &'a str,
    numbers: [u64; 2],
    colors: [Color; 2],
    moves: bool,
}

struct Rolling {
    of: String,
    numbers: [Slide; 2],
}

/// Those of the folder `of`: from one folder to another they do not roll.
pub(super) fn counts<'a, Message: 'a>(
    of: &'a str,
    numbers: [u64; 2],
    colors: [Color; 2],
    moves: bool,
) -> Element<'a, Message> {
    Element::new(Counts { of, numbers, colors, moves })
}

impl Counts<'_> {
    fn shown(&self, rolling: &Rolling) -> [String; 2] {
        let now = |index: usize| {
            let slide = &rolling.numbers[index];
            // At rest it is the number itself: a float has not all of them.
            if slide.is_still() { self.numbers[index] } else { slide.now.round().max(0.0) as u64 }
        };
        labels(now(0), now(1))
    }
}

impl<Message> Widget<Message, Theme, Renderer> for Counts<'_> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<Rolling>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(Rolling {
            of: self.of.to_owned(),
            numbers: self.numbers.map(|number| Slide::at(number as f32)),
        })
    }

    fn diff(&self, tree: &mut Tree) {
        let rolling = tree.state.downcast_mut::<Rolling>();
        let moves = self.moves && rolling.of == self.of;
        if rolling.of != self.of {
            self.of.clone_into(&mut rolling.of);
        }
        for (slide, number) in rolling.numbers.iter_mut().zip(self.numbers) {
            slide.turn(number as f32, moves);
        }
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Shrink, Length::Shrink)
    }

    fn layout(&mut self, tree: &mut Tree, _: &Renderer, _: &layout::Limits) -> layout::Node {
        let sizes = self.shown(tree.state.downcast_ref()).map(|number| measure(&number));
        let removed = layout::Node::new(sizes[1]).translate(Vector::new(sizes[0].width + GAP, 0.0));
        let size = Size::new(sizes[0].width + GAP + sizes[1].width, sizes[0].height);
        layout::Node::with_children(size, vec![layout::Node::new(sizes[0]), removed])
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        _: &Renderer,
        operation: &mut dyn Operation,
    ) {
        let shown = self.shown(tree.state.downcast_ref());
        for (number, place) in shown.iter().zip(layout.children()) {
            operation.text(None, place.bounds(), number);
        }
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        _: Layout<'_>,
        _: mouse::Cursor,
        _: &Renderer,
        _: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        _: &Rectangle,
    ) {
        if let Event::Window(window::Event::RedrawRequested(now)) = event {
            let [added, removed] = &mut tree.state.downcast_mut::<Rolling>().numbers;
            if added.advance(*now) | removed.advance(*now) {
                shell.invalidate_layout();
                shell.request_redraw_at(*now + SHORT_FRAME);
            }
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
        let shown = self.shown(tree.state.downcast_ref());
        for ((number, color), place) in shown.into_iter().zip(self.colors).zip(layout.children()) {
            let bounds = place.bounds();
            renderer.fill_text(written(number, bounds.size()), bounds.position(), color, *viewport);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn s11_the_numbers_have_their_thousands_apart() {
        assert_eq!(labels(2072, 132), ["+2,072", "−132"]);
        assert_eq!(labels(0, 1_234_567), ["+0", "−1,234,567"]);
        assert_eq!(labels(999, 1000), ["+999", "−1,000"]);
    }
}
