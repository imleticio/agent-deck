//! The bar that sets the effort of a model: it fills up to the level in use, with a stop for each.

use iced::advanced::widget::{Tree, tree};
use iced::advanced::{Clipboard, Layout, Renderer as _, Shell, Widget, layout, mouse, renderer};
use iced::{Border, Color, Element, Event, Fill, Length, Point, Rectangle, Renderer, Size, Theme};

use crate::styles;
use crate::theme::Palette;

const HEIGHT: f32 = 24.0;
const KNOB: f32 = 18.0;
const STOP: f32 = 4.0;

struct EffortBar<'a, Message> {
    stops: usize,
    /// `None`: the model's own level, so nothing is filled.
    chosen: Option<usize>,
    palette: &'static Palette,
    on_pick: Box<dyn Fn(usize) -> Message + 'a>,
}

#[derive(Default)]
struct Drag {
    held: bool,
    /// The last stop published: the app may not have drawn it yet.
    last: Option<usize>,
}

pub(crate) fn effort_bar<'a, Message: 'a>(
    stops: usize,
    chosen: Option<usize>,
    palette: &'static Palette,
    on_pick: impl Fn(usize) -> Message + 'a,
) -> Element<'a, Message> {
    Element::new(EffortBar {
        stops,
        chosen,
        palette,
        on_pick: Box::new(on_pick),
    })
}

impl<Message> EffortBar<'_, Message> {
    /// Where the center of a stop is.
    fn center(&self, stop: usize, bar: Rectangle) -> f32 {
        let gaps = self.stops.saturating_sub(1).max(1) as f32;
        bar.x + HEIGHT / 2.0 + (bar.width - HEIGHT) * stop as f32 / gaps
    }

    /// The stop closest to `x`.
    fn stop_at(&self, x: f32, bar: Rectangle) -> usize {
        let last = self.stops.saturating_sub(1);
        let part = (x - bar.x - HEIGHT / 2.0) / (bar.width - HEIGHT).max(1.0);
        ((part.clamp(0.0, 1.0) * last as f32).round() as usize).min(last)
    }
}

impl<Message> Widget<Message, Theme, Renderer> for EffortBar<'_, Message> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<Drag>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(Drag::default())
    }

    fn size(&self) -> Size<Length> {
        Size::new(Fill, Length::Fixed(HEIGHT))
    }

    fn layout(&mut self, _: &mut Tree, _: &Renderer, limits: &layout::Limits) -> layout::Node {
        layout::atomic(limits, Fill, HEIGHT)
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
        _: &Rectangle,
    ) {
        let drag = tree.state.downcast_mut::<Drag>();
        let bar = layout.bounds();
        match event {
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left))
                if cursor.is_over(bar) && self.stops > 0 =>
            {
                drag.held = true;
                drag.last = self.chosen;
            }
            Event::Mouse(mouse::Event::CursorMoved { .. }) if drag.held => {}
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) if drag.held => {
                drag.held = false;
                return shell.capture_event();
            }
            _ => return,
        }
        if let Some(at) = cursor.position() {
            let stop = self.stop_at(at.x, bar);
            if drag.last != Some(stop) {
                drag.last = Some(stop);
                shell.publish((self.on_pick)(stop));
            }
        }
        shell.capture_event();
    }

    fn draw(
        &self,
        _: &Tree,
        renderer: &mut Renderer,
        _: &Theme,
        _: &renderer::Style,
        layout: Layout<'_>,
        _: mouse::Cursor,
        _: &Rectangle,
    ) {
        let p = self.palette;
        let bar = layout.bounds();
        let mut round = |bounds: Rectangle, color: Color| {
            let quad = renderer::Quad {
                bounds,
                border: Border::default().rounded(bounds.height / 2.0),
                ..renderer::Quad::default()
            };
            renderer.fill_quad(quad, color);
        };
        let dot = |x: f32, size: f32| {
            let corner = Point::new(x - size / 2.0, bar.center_y() - size / 2.0);
            Rectangle::new(corner, Size::new(size, size))
        };
        round(bar, styles::over(p.card, p.border));
        let filled = self.chosen.map(|stop| self.center(stop, bar));
        if let Some(x) = filled {
            let width = x - bar.x + HEIGHT / 2.0;
            round(Rectangle { width, ..bar }, p.primary);
        }
        for stop in 0..self.stops {
            let x = self.center(stop, bar);
            let color = if filled.is_some_and(|end| x <= end) {
                p.primary_foreground
            } else {
                p.muted_foreground
            };
            round(dot(x, STOP), color.scale_alpha(0.6));
        }
        if let Some(x) = filled {
            round(dot(x, KNOB), p.primary_foreground);
        }
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _: &Rectangle,
        _: &Renderer,
    ) -> mouse::Interaction {
        if tree.state.downcast_ref::<Drag>().held {
            mouse::Interaction::Grabbing
        } else if cursor.is_over(layout.bounds()) {
            mouse::Interaction::Pointer
        } else {
            mouse::Interaction::None
        }
    }
}
