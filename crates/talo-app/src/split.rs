//! The chat with the side panel at its right, which slides in and out, grows and shrinks. As the rest of
//! what moves ([`crate::motion`]), it asks for its own next frame and the app is not built again.

use std::time::{Duration, Instant};

use iced::advanced::widget::{Operation, Tree, tree};
use iced::advanced::{Clipboard, Layout, Shell, Widget, layout, mouse, overlay, renderer};
use iced::{
    Element, Event, Length, Point, Rectangle, Renderer, Size, Theme, Vector, window,
};

use crate::motion::{SHORT_FRAME, eased_out};

/// How long the panel takes to get to its width.
const SLIDE: Duration = Duration::from_millis(280);

/// The widths that are wanted. The panel is drawn over the chat, which leaves it `beside`: less than
/// `panel` when it covers part of the chat, or all of it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Widths {
    /// 0: it is closed.
    pub(crate) panel: f32,
    pub(crate) beside: f32,
}

struct Split<'a, Message> {
    /// The chat and the panel.
    sides: [Element<'a, Message>; 2],
    widths: Widths,
    moves: bool,
}

/// `chat` and `panel`. Closed, the panel is not laid out nor drawn, and gets no events.
pub(crate) fn split<'a, Message: 'a>(
    chat: impl Into<Element<'a, Message>>,
    panel: impl Into<Element<'a, Message>>,
    widths: Widths,
    moves: bool,
) -> Element<'a, Message> {
    Element::new(Split {
        sides: [chat.into(), panel.into()],
        widths,
        moves,
    })
}

/// A width on its way to another one.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Slide {
    to: f32,
    pub(crate) now: f32,
    from: f32,
    begins: bool,
    start: Option<Instant>,
}

impl Slide {
    pub(crate) fn at(width: f32) -> Self {
        Self { to: width, now: width, from: width, begins: false, start: None }
    }

    pub(crate) fn turn(&mut self, to: f32, moves: bool) {
        if !moves {
            // Also what was on its way.
            *self = Self::at(to);
        } else if self.to != to {
            *self = Self { to, from: self.now, begins: true, start: None, ..*self };
        }
    }

    /// It is where it goes.
    pub(crate) fn is_still(&self) -> bool {
        !self.begins && self.start.is_none()
    }

    /// Goes on to `now`; whether it changed.
    pub(crate) fn advance(&mut self, now: Instant) -> bool {
        if std::mem::take(&mut self.begins) {
            self.start = Some(now);
        }
        let Some(start) = self.start else {
            return false;
        };
        let passed = now.saturating_duration_since(start).as_secs_f32() / SLIDE.as_secs_f32();
        self.now = self.from + (self.to - self.from) * eased_out(passed.min(1.0));
        if passed >= 1.0 {
            self.now = self.to;
            self.start = None;
        }
        true
    }
}

struct Sides {
    panel: Slide,
    beside: Slide,
    /// The width of the panel's contents while it slides in or out: whole from the start, so they are
    /// not laid out narrower and narrower. `None`: they have the panel's.
    whole: Option<f32>,
}

impl Sides {
    fn new(widths: Widths) -> Self {
        Self {
            panel: Slide::at(widths.panel),
            beside: Slide::at(widths.beside),
            whole: None,
        }
    }

    fn turn(&mut self, widths: Widths, moves: bool) {
        if moves && widths.panel != self.panel.to {
            if self.panel.now == 0.0 {
                self.whole = Some(widths.panel);
            } else if widths.panel == 0.0 {
                self.whole = Some(self.whole.unwrap_or(self.panel.now));
            }
        }
        self.panel.turn(widths.panel, moves);
        self.beside.turn(widths.beside, moves);
        if !moves {
            self.whole = None;
        }
    }

    fn advance(&mut self, now: Instant) -> bool {
        let panel = self.panel.advance(now);
        let beside = self.beside.advance(now);
        if panel && self.panel.start.is_none() {
            self.whole = None;
        }
        panel || beside
    }

    /// From before its first frame: what opens it may give the keyboard to a field in it.
    fn is_open(&self) -> bool {
        self.panel.now > 0.0 || self.panel.to > 0.0
    }
}

impl<Message> Split<'_, Message> {
    /// The parts that are there, each with its state and its place.
    fn shown<'s, 'l>(
        tree: &Tree,
        layout: Layout<'l>,
    ) -> impl Iterator<Item = (usize, Layout<'l>)> + use<'s, 'l, Message> {
        let open = tree.state.downcast_ref::<Sides>().is_open();
        layout.children().enumerate().take(if open { 2 } else { 1 })
    }

    /// What is seen of the panel.
    fn seen(layout: Layout<'_>, panel: Layout<'_>) -> Option<Rectangle> {
        layout.bounds().intersection(&panel.bounds())
    }
}

impl<Message> Widget<Message, Theme, Renderer> for Split<'_, Message> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<Sides>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(Sides::new(self.widths))
    }

    fn children(&self) -> Vec<Tree> {
        self.sides.iter().map(Tree::new).collect()
    }

    fn diff(&self, tree: &mut Tree) {
        tree.state.downcast_mut::<Sides>().turn(self.widths, self.moves);
        tree.diff_children(&self.sides);
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Fill)
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let size = limits.max();
        let sides = tree.state.downcast_ref::<Sides>();
        let (panel, whole, open) = (sides.panel.now, sides.whole, sides.is_open());
        let limits = |width: f32| {
            let size = Size::new(width.max(0.0), size.height);
            layout::Limits::new(size, size)
        };
        let beside = limits(size.width - sides.beside.now);
        let [chat_tree, panel_tree] = &mut tree.children[..] else {
            return layout::Node::new(size);
        };
        let [chat, contents] = &mut self.sides;
        let chat = chat.as_widget_mut().layout(chat_tree, renderer, &beside);
        let contents = if open {
            let limits = limits(whole.unwrap_or(panel));
            let contents = contents.as_widget_mut().layout(panel_tree, renderer, &limits);
            contents.move_to(Point::new(size.width - panel, 0.0))
        } else {
            layout::Node::new(Size::ZERO)
        };
        layout::Node::with_children(size, vec![chat, contents])
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        operation.container(None, layout.bounds());
        let shown: Vec<_> = Self::shown(tree, layout).collect();
        operation.traverse(&mut |operation| {
            for (index, layout) in &shown {
                let side = self.sides[*index].as_widget_mut();
                side.operate(&mut tree.children[*index], *layout, renderer, operation);
            }
        });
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
        if let Event::Window(window::Event::RedrawRequested(now)) = event
            && tree.state.downcast_mut::<Sides>().advance(*now)
        {
            shell.invalidate_layout();
            shell.request_redraw_at(*now + SHORT_FRAME);
        }
        let shown: Vec<_> = Self::shown(tree, layout).collect();
        let panel = shown.get(1).and_then(|(_, panel)| Self::seen(layout, *panel));
        for (index, inside) in shown {
            // The chat under the panel has no mouse.
            let over = panel.is_some_and(|panel| cursor.is_over(panel));
            let cursor = if index == 0 && over { cursor.levitate() } else { cursor };
            let seen = if index == 0 { Some(*viewport) } else { panel };
            let side = self.sides[index].as_widget_mut();
            side.update(
                &mut tree.children[index],
                event,
                inside,
                cursor,
                renderer,
                clipboard,
                shell,
                &seen.unwrap_or(*viewport),
            );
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
        let shown: Vec<_> = Self::shown(tree, layout).collect();
        let on_panel = shown
            .get(1)
            .and_then(|(_, panel)| Self::seen(layout, *panel))
            .is_some_and(|panel| cursor.is_over(panel));
        let Some((index, inside)) = shown.get(usize::from(on_panel)) else {
            return mouse::Interaction::default();
        };
        let side = self.sides[*index].as_widget();
        side.mouse_interaction(&tree.children[*index], *inside, cursor, viewport, renderer)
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
        use iced::advanced::Renderer as _;
        for (index, inside) in Self::shown(tree, layout) {
            let side = self.sides[index].as_widget();
            let tree = &tree.children[index];
            if index == 0 {
                side.draw(tree, renderer, theme, style, inside, cursor, viewport);
            } else if let Some(seen) = Self::seen(layout, inside) {
                renderer.with_layer(seen, |renderer| {
                    side.draw(tree, renderer, theme, style, inside, cursor, &seen);
                });
            }
        }
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, Renderer>> {
        let shown = Self::shown(tree, layout).count();
        let overlays: Vec<_> = self
            .sides
            .iter_mut()
            .zip(&mut tree.children)
            .zip(layout.children())
            .take(shown)
            .filter_map(|((side, tree), layout)| {
                let side = side.as_widget_mut();
                side.overlay(tree, layout, renderer, viewport, translation)
            })
            .collect();
        (!overlays.is_empty()).then(|| overlay::Group::with_children(overlays).overlay())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CLOSED: Widths = Widths { panel: 0.0, beside: 0.0 };
    const OPEN: Widths = Widths { panel: 500.0, beside: 500.0 };

    #[test]
    fn it_slides_in_with_its_contents_whole_and_out_again() {
        let mut sides = Sides::new(CLOSED);
        let start = Instant::now();
        assert!(!sides.is_open() && !sides.advance(start), "at rest there are no frames");
        sides.turn(OPEN, true);
        assert!(sides.advance(start) && sides.advance(start + SLIDE / 2));
        assert!(sides.panel.now > 250.0 && sides.panel.now < 500.0, "{}", sides.panel.now);
        assert_eq!(sides.whole, Some(500.0));

        // Closed halfway, it goes back from where it is.
        let half = sides.panel.now;
        sides.turn(CLOSED, true);
        assert!(sides.advance(start + SLIDE));
        assert_eq!((sides.panel.now, sides.whole), (half, Some(500.0)));
        assert!(sides.advance(start + SLIDE * 2));
        assert!(!sides.is_open() && sides.whole.is_none());
        assert!(!sides.advance(start + SLIDE * 3));
    }

    #[test]
    fn open_it_grows_with_its_contents_and_a_drag_is_followed_at_once() {
        let mut sides = Sides::new(OPEN);
        let start = Instant::now();
        sides.turn(Widths { panel: 1000.0, beside: 500.0 }, true);
        sides.advance(start);
        sides.advance(start + SLIDE / 2);
        assert!(sides.panel.now > 500.0 && sides.whole.is_none());
        assert_eq!(sides.beside.now, 500.0, "what is under it stays as it is");
        sides.turn(Widths { panel: 430.0, beside: 430.0 }, false);
        assert_eq!((sides.panel.now, sides.beside.now), (430.0, 430.0));
        assert!(!sides.advance(start + SLIDE));
    }

    #[test]
    fn s11_a_centered_column_ends_before_the_card_and_is_narrower_only_without_room() {
        let room = super::Room { taken: 284.0, column: 736.0 };
        for (full, width) in [(1600.0, 736.0), (1200.0, 736.0), (1020.0, 736.0), (800.0, 516.0)] {
            let inner = room.beside(full);
            let column = inner.min(room.column);
            assert_eq!(column, width, "in {full}");
            assert!((inner + column) / 2.0 <= full - room.taken, "in {full}");
        }
        assert_eq!(room.beside(1600.0), 1600.0, "it does not touch it");
    }
}

/// The room that something over the chat takes at its right.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Room {
    pub(crate) taken: f32,
    /// How wide what is centered gets.
    pub(crate) column: f32,
}

impl Room {
    /// The width in which a centered column ends before what is over the chat, `full` wide: it goes to
    /// the left while it can, and is narrower only then.
    fn beside(self, full: f32) -> f32 {
        let free = full - self.taken;
        if free >= self.column { (2.0 * free - self.column).min(full) } else { free.max(0.0) }
    }
}

struct Aside<'a, Message> {
    content: Element<'a, Message>,
    room: Room,
    open: bool,
    moves: bool,
}

/// `content`, as wide as it can, which leaves `room` at its right while that is `open`. Another width of
/// the window is followed at once.
pub(crate) fn aside<'a, Message: 'a>(
    content: impl Into<Element<'a, Message>>,
    room: Room,
    open: bool,
    moves: bool,
) -> Element<'a, Message> {
    Element::new(Aside { content: content.into(), room, open, moves })
}

impl<Message> Widget<Message, Theme, Renderer> for Aside<'_, Message> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<Slide>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(Slide::at(f32::from(u8::from(self.open))))
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }

    fn diff(&self, tree: &mut Tree) {
        let open = f32::from(u8::from(self.open));
        tree.state.downcast_mut::<Slide>().turn(open, self.moves);
        tree.diff_children(std::slice::from_ref(&self.content));
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, self.content.as_widget().size().height)
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let full = limits.max().width;
        let out = tree.state.downcast_ref::<Slide>().now;
        let width = full + (self.room.beside(full) - full) * out;
        let content = self.content.as_widget_mut();
        let content = content.layout(&mut tree.children[0], renderer, &limits.max_width(width));
        layout::Node::with_children(Size::new(full, content.size().height), vec![content])
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        for inside in layout.children() {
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
        if let Event::Window(window::Event::RedrawRequested(now)) = event
            && tree.state.downcast_mut::<Slide>().advance(*now)
        {
            shell.invalidate_layout();
            shell.request_redraw_at(*now + SHORT_FRAME);
        }
        for inside in layout.children() {
            let content = self.content.as_widget_mut();
            let tree = &mut tree.children[0];
            content.update(tree, event, inside, cursor, renderer, clipboard, shell, viewport);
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
        layout.children().next().map_or_else(mouse::Interaction::default, |inside| {
            let content = self.content.as_widget();
            content.mouse_interaction(&tree.children[0], inside, cursor, viewport, renderer)
        })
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
        for inside in layout.children() {
            let content = self.content.as_widget();
            content.draw(&tree.children[0], renderer, theme, style, inside, cursor, viewport);
        }
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, Renderer>> {
        let inside = layout.children().next()?;
        let content = self.content.as_widget_mut();
        content.overlay(&mut tree.children[0], inside, renderer, viewport, translation)
    }
}
