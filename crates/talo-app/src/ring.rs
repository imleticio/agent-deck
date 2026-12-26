//! The ring around the circle of a project (HU #7): its most urgent state, in its color. The one of a
//! project at work turns, and asks for its own next frame as a text cursor does: the app is not built
//! again, and with nothing at work on screen there are no frames. The icon of a thread at work turns
//! with it.

use std::sync::LazyLock;

use iced::advanced::svg::{Handle, Renderer as _, Svg};
use iced::advanced::widget::{Tree, tree};
use iced::advanced::{Clipboard, Layout, Shell, Widget, layout, mouse, renderer};
use iced::{Color, Element, Event, Length, Rectangle, Renderer, Size, Theme, window};
use talo_core::services::thread_state::State;

use crate::icons::{Icon, svg_source};
use crate::motion;

/// Its outer side.
pub const SIZE: f32 = 26.0;

/// The frames of a turn.
const STEP_COUNT: usize = 24;

/// What a project has around its circle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ring {
    /// Its room, so the names stay in line.
    Empty,
    /// The most urgent of its threads.
    State(State),
    /// Its folder is gone.
    Gone,
}

static WHOLE: LazyLock<Handle> = LazyLock::new(|| drawing(r#"stroke-width="1.75""#, 0));
static DASHED: LazyLock<Handle> =
    LazyLock::new(|| drawing(r#"stroke-width="1.25" stroke-dasharray="2 3.16""#, 0));

/// Each step of a turn: the pixels of one, turned, would have rough edges.
static STEPS: LazyLock<Vec<Handle>> = LazyLock::new(|| {
    let part = r#"stroke-width="1.75" stroke-linecap="round" stroke-dasharray="46 26.26""#;
    let step = |step| drawing(part, step * 360 / STEP_COUNT);
    (0..STEP_COUNT).map(step).collect()
});

/// The same for the icon of a thread at work.
static ICON_STEPS: LazyLock<Vec<Handle>> = LazyLock::new(|| {
    let source = svg_source(Icon::Working);
    let source = String::from_utf8_lossy(&source);
    let step = |step| {
        let degrees = step * 360 / STEP_COUNT;
        let turned = format!(r#"<path transform="rotate({degrees} 12 12)""#);
        Handle::from_memory(source.replace("<path", &turned).into_bytes())
    };
    (0..STEP_COUNT).map(step).collect()
});

/// The ring with the width and dashes of `stroke`, turned some `degrees`.
fn drawing(stroke: &str, degrees: usize) -> Handle {
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 26 26"><circle cx="13" cy="13" r="11.5" fill="none" stroke="black" {stroke} transform="rotate({degrees} 13 13)"/></svg>"#
    );
    Handle::from_memory(svg.into_bytes())
}

struct View {
    /// The steps of a turn, or the only one.
    steps: &'static [Handle],
    size: f32,
    color: Color,
    turns: bool,
}

/// The step a ring is in.
#[derive(Default)]
struct Step(usize);

/// `ring` in `color`; the one of a project at work is still unless `moves`.
pub(crate) fn view<'a, Message: 'a>(ring: Ring, color: Color, moves: bool) -> Element<'a, Message> {
    let steps = match ring {
        Ring::Empty | Ring::State(State::Exited | State::Idle) => return iced::widget::space().into(),
        Ring::State(State::Working) => STEPS.as_slice(),
        Ring::State(_) => std::slice::from_ref(&*WHOLE),
        Ring::Gone => std::slice::from_ref(&*DASHED),
    };
    let turns = moves && ring == Ring::State(State::Working);
    Element::new(View {
        steps,
        size: SIZE,
        color,
        turns,
    })
}

/// The icon of a thread at work, `size` points square; still unless `moves`.
pub(crate) fn spinner<'a, Message: 'a>(size: f32, color: Color, moves: bool) -> Element<'a, Message> {
    Element::new(View {
        steps: &ICON_STEPS,
        size,
        color,
        turns: moves,
    })
}

impl<Message> Widget<Message, Theme, Renderer> for View {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<Step>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(Step::default())
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Fixed(self.size), Length::Fixed(self.size))
    }

    fn layout(&mut self, _: &mut Tree, _: &Renderer, limits: &layout::Limits) -> layout::Node {
        layout::atomic(limits, self.size, self.size)
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        _: mouse::Cursor,
        _: &Renderer,
        _: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        // Scrolled out of sight it stops; what brings it back draws a frame.
        if let Event::Window(window::Event::RedrawRequested(now)) = event
            && self.turns
            && layout.bounds().intersects(viewport)
        {
            let (frame, next) = motion::frame(*now);
            tree.state.downcast_mut::<Step>().0 = frame;
            shell.request_redraw_at(next);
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
        let step = tree.state.downcast_ref::<Step>().0;
        let drawing = self.steps[step % self.steps.len()].clone();
        renderer.draw_svg(Svg::new(drawing).color(self.color), bounds, *viewport);
    }
}
