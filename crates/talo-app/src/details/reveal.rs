//! A surface that floats: it comes out of a corner and goes back to it, and grows and shrinks to what it
//! has. As the rest of what moves ([`crate::motion`]), it asks for its own next frame.

use iced::advanced::widget::{Operation, Tree, tree};
use iced::advanced::{Clipboard, Layout, Renderer as _, Shell, Widget, layout, mouse, overlay, renderer};
use iced::widget::container;
use iced::{
    Color, Element, Event, Length, Point, Rectangle, Renderer, Size, Theme, Transformation, Vector,
    border, window,
};

use crate::motion::SHORT_FRAME;
use crate::split::Slide;

/// Its size as it comes out.
const SMALL: f32 = 0.95;
/// How far up it comes from.
const RISE: f32 = 8.0;
/// The surface is whole on the way before what it has is seen.
const SURFACE: f32 = 0.35;

/// How it is there.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Look {
    pub(crate) open: bool,
    /// Otherwise it is neither drawn nor pressed, and comes back as it was, without moving.
    pub(crate) there: bool,
    /// It also comes out if it is new.
    pub(crate) enters: bool,
    pub(crate) moves: bool,
    /// How far from its right end it comes out of; `None`: of its left end.
    pub(crate) from_right: Option<f32>,
}

struct Reveal<'a, Message> {
    content: Element<'a, Message>,
    style: container::Style,
    look: Look,
}

struct Shown {
    out: Slide,
    height: Option<Slide>,
}

/// `content` on `style`, whose background is a color.
pub(crate) fn reveal<'a, Message: 'a>(
    content: impl Into<Element<'a, Message>>,
    style: container::Style,
    look: Look,
) -> Element<'a, Message> {
    Element::new(Reveal { content: content.into(), style, look })
}

impl<Message> Reveal<'_, Message> {
    /// Whether it gets events.
    fn is_there(&self) -> bool {
        self.look.open && self.look.there
    }
}

impl<Message> Widget<Message, Theme, Renderer> for Reveal<'_, Message> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<Shown>()
    }

    fn state(&self) -> tree::State {
        let open = f32::from(u8::from(self.look.open));
        let mut out = Slide::at(open);
        if self.look.enters && self.look.moves {
            out = Slide::at(0.0);
            out.turn(open, true);
        }
        tree::State::new(Shown { out, height: None })
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }

    fn diff(&self, tree: &mut Tree) {
        let open = f32::from(u8::from(self.look.open));
        let moves = self.look.moves && self.look.there;
        tree.state.downcast_mut::<Shown>().out.turn(open, moves);
        tree.diff_children(std::slice::from_ref(&self.content));
    }

    fn size(&self) -> Size<Length> {
        Size::new(self.content.as_widget().size().width, Length::Shrink)
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let content = self.content.as_widget_mut();
        let content = content.layout(&mut tree.children[0], renderer, limits);
        let size = content.size();
        let shown = tree.state.downcast_mut::<Shown>();
        let moves = self.look.moves && self.look.there && shown.out.now > 0.0;
        let height = shown.height.get_or_insert_with(|| Slide::at(size.height));
        height.turn(size.height, moves);
        layout::Node::with_children(Size::new(size.width, height.now), vec![content])
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        if let Some(inside) = layout.children().next().filter(|_| self.is_there()) {
            let content = self.content.as_widget_mut();
            content.operate(&mut tree.children[0], inside, renderer, operation);
        }
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        if let Event::Window(window::Event::RedrawRequested(now)) = event {
            let shown = tree.state.downcast_mut::<Shown>();
            let grows = shown.height.as_mut().is_some_and(|height| height.advance(*now));
            if grows {
                shell.invalidate_layout();
            }
            if shown.out.advance(*now) || grows {
                shell.request_redraw_at(*now + SHORT_FRAME);
            }
        }
        let inside = layout.children().next().filter(|_| self.is_there());
        let seen = layout.bounds().intersection(viewport);
        if let (Some(inside), Some(seen)) = (inside, seen) {
            let content = self.content.as_widget_mut();
            let tree = &mut tree.children[0];
            content.update(tree, event, inside, cursor, renderer, clipboard, shell, &seen);
            // What is behind it is not pressed.
            let pressed = matches!(event, Event::Mouse(mouse::Event::ButtonPressed(_)));
            if pressed && cursor.is_over(layout.bounds()) {
                shell.capture_event();
            }
        }
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        let inside = layout.children().next().filter(|_| self.is_there());
        let Some(inside) = inside.filter(|_| cursor.is_over(layout.bounds())) else {
            return mouse::Interaction::None;
        };
        let content = self.content.as_widget();
        content
            .mouse_interaction(&tree.children[0], inside, cursor, viewport, renderer)
            .max(mouse::Interaction::Idle)
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let shown = tree.state.downcast_ref::<Shown>();
        let out = shown.out.now;
        let Some(inside) = layout.children().next().filter(|_| self.look.there && out > 0.0) else {
            return;
        };
        let bounds = layout.bounds();
        let there = (out / SURFACE).min(1.0);
        let surface = container::Style {
            background: self.style.background.map(|it| it.scale_alpha(there)),
            border: self.style.border.color(self.style.border.color.scale_alpha(there)),
            shadow: iced::Shadow {
                color: self.style.shadow.color.scale_alpha(there),
                ..self.style.shadow
            },
            ..self.style
        };
        let text = renderer::Style {
            text_color: self.style.text_color.unwrap_or(style.text_color),
        };
        let draw = |renderer: &mut Renderer, viewport: &Rectangle| {
            container::draw_background(renderer, &surface, bounds);
            let content = self.content.as_widget();
            let tree = &tree.children[0];
            let clipped = inside.bounds().height > bounds.height;
            if out == 1.0 && !clipped {
                return content.draw(tree, renderer, theme, &text, inside, cursor, viewport);
            }
            if there < 1.0 {
                return;
            }
            renderer.with_layer(bounds, |renderer| {
                content.draw(tree, renderer, theme, &text, inside, cursor, &bounds);
            });
            // What is in it cannot be drawn half seen, so its surface over it is what goes away.
            let veil = (1.0 - out) / (1.0 - SURFACE);
            if let Some(iced::Background::Color(color)) = self.style.background {
                renderer.with_layer(bounds, |renderer| {
                    let quad = renderer::Quad {
                        bounds: bounds.shrink(1.0),
                        border: border::rounded(self.style.border.radius),
                        ..renderer::Quad::default()
                    };
                    renderer.fill_quad(quad, Color { a: color.a * veil, ..color });
                });
            }
        };
        if out == 1.0 {
            return draw(renderer, viewport);
        }
        let x = match self.look.from_right {
            Some(right) => bounds.x + bounds.width - right,
            None => bounds.x,
        };
        let corner = Point::new(x, bounds.y) - Point::ORIGIN;
        let size = SMALL + (1.0 - SMALL) * out;
        let up = Vector::new(0.0, -RISE * (1.0 - out));
        renderer.with_translation(corner + up, |renderer| {
            renderer.with_transformation(Transformation::scale(size), |renderer| {
                renderer.with_translation(corner * -1.0, |renderer| draw(renderer, &bounds));
            });
        });
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, Renderer>> {
        let inside = layout.children().next().filter(|_| self.is_there())?;
        let content = self.content.as_widget_mut();
        content.overlay(&mut tree.children[0], inside, renderer, viewport, translation)
    }
}
