//! What the diff is laid out with: files one under another, whose headings stay at the top while they are
//! read, and the scopes, whose mark slides to the chosen one.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use iced::advanced::widget::{Operation, Tree, tree};
use iced::advanced::{
    Clipboard, Layout, Renderer as _, Shell, Widget, layout, mouse, overlay, renderer,
};
use iced::{
    Border, Color, Element, Event, Length, Point, Rectangle, Renderer, Size, Theme, Vector, border, window,
};

use crate::motion::{SHORT_FRAME, eased_out};
use crate::theme::RADIUS_MD;

struct Apart<'a, Message> {
    key: u64,
    content: Element<'a, Message>,
}

/// `content`, which starts anew with another `key`: what is scrolled in a thread is not in the next one.
pub(super) fn apart<'a, Message: 'a>(
    key: u64,
    content: impl Into<Element<'a, Message>>,
) -> Element<'a, Message> {
    Element::new(Apart { key, content: content.into() })
}

impl<Message> Widget<Message, Theme, Renderer> for Apart<'_, Message> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<u64>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(self.key)
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }

    fn diff(&self, tree: &mut Tree) {
        let key = std::mem::replace(tree.state.downcast_mut::<u64>(), self.key);
        if key == self.key {
            tree.diff_children(std::slice::from_ref(&self.content));
        } else {
            tree.children = self.children();
        }
    }

    fn size(&self) -> Size<Length> {
        self.content.as_widget().size()
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        self.content.as_widget_mut().layout(&mut tree.children[0], renderer, limits)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        self.content.as_widget_mut().operate(&mut tree.children[0], layout, renderer, operation);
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
        let content = self.content.as_widget_mut();
        let tree = &mut tree.children[0];
        content.update(tree, event, layout, cursor, renderer, clipboard, shell, viewport);
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        let content = self.content.as_widget();
        content.mouse_interaction(&tree.children[0], layout, cursor, viewport, renderer)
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
        let content = self.content.as_widget();
        content.draw(&tree.children[0], renderer, theme, style, layout, cursor, viewport);
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, Renderer>> {
        let content = self.content.as_widget_mut();
        content.overlay(&mut tree.children[0], layout, renderer, viewport, translation)
    }
}

/// A heading and what is under it.
pub(super) struct Section<'a, Message> {
    /// Its own among the others: it keeps its state in another place.
    pub(super) key: u64,
    pub(super) heading: Element<'a, Message>,
    pub(super) content: Element<'a, Message>,
}

struct Sections<'a, Message> {
    keys: Vec<u64>,
    /// The heading and the content of each one, by turns.
    parts: Vec<Element<'a, Message>>,
    above: f32,
    below: f32,
    width: f32,
}

/// `sections` one under another in a scrollable `width` wide, with room `above` and `below` for those
/// that are not there because they are far. The heading of the one that is read stays at the top, and all
/// of them stay when it is scrolled sideways.
pub(super) fn sections<'a, Message: 'a>(
    sections: Vec<Section<'a, Message>>,
    above: f32,
    below: f32,
    width: f32,
) -> Element<'a, Message> {
    let keys = sections.iter().map(|section| section.key).collect();
    let parts = sections.into_iter().flat_map(|section| [section.heading, section.content]);
    Element::new(Sections { keys, parts: parts.collect(), above, below, width })
}

/// How far from its place the heading of a section is, to stay in `seen`.
fn stays(heading: Rectangle, content: Rectangle, seen: &Rectangle) -> Vector {
    // The next one pushes it up.
    let most = content.height.max(0.0);
    Vector::new(seen.x - heading.x, (seen.y - heading.y).clamp(0.0, most))
}

/// The headings and the contents of `layout`, each with its place among them.
fn pairs<'l>(layout: Layout<'l>) -> impl Iterator<Item = (usize, Layout<'l>, Layout<'l>)> {
    let headings = layout.children().step_by(2);
    let contents = layout.children().skip(1).step_by(2);
    headings.zip(contents).enumerate().map(|(index, (heading, content))| (index * 2, heading, content))
}

/// For the content behind a heading that stays, the mouse is not on it.
fn behind(cursor: mouse::Cursor, heading: Rectangle) -> mouse::Cursor {
    if cursor.is_over(heading) { cursor.levitate() } else { cursor }
}

impl<Message> Widget<Message, Theme, Renderer> for Sections<'_, Message> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<Vec<u64>>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(self.keys.clone())
    }

    fn children(&self) -> Vec<Tree> {
        self.parts.iter().map(Tree::new).collect()
    }

    fn diff(&self, tree: &mut Tree) {
        let keys = tree.state.downcast_mut::<Vec<u64>>();
        if *keys != self.keys {
            let mut states = std::mem::take(&mut tree.children).into_iter();
            let mut before: HashMap<u64, [Tree; 2]> = HashMap::new();
            for key in keys.iter() {
                if let (Some(heading), Some(content)) = (states.next(), states.next()) {
                    before.insert(*key, [heading, content]);
                }
            }
            for (key, parts) in self.keys.iter().zip(self.parts.chunks(2)) {
                match before.remove(key) {
                    Some(states) => tree.children.extend(states),
                    None => tree.children.extend(parts.iter().map(Tree::new)),
                }
            }
            keys.clone_from(&self.keys);
        }
        tree.diff_children(&self.parts);
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Shrink, Length::Shrink)
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        _limits: &layout::Limits,
    ) -> layout::Node {
        let heading = layout::Limits::new(Size::ZERO, Size::new(self.width, f32::INFINITY));
        let shrink = Size::new(true, true);
        let least = Size::new(self.width, 0.0);
        let content = layout::Limits::with_compression(least, Size::INFINITE, shrink);
        let mut size = Size::new(self.width, self.above);
        let mut nodes = Vec::with_capacity(self.parts.len());
        for (index, (part, tree)) in self.parts.iter_mut().zip(&mut tree.children).enumerate() {
            let limits = if index % 2 == 0 { &heading } else { &content };
            let node = part.as_widget_mut().layout(tree, renderer, limits);
            let node = node.move_to(Point::new(0.0, size.height));
            size.height += node.size().height;
            size.width = size.width.max(node.size().width);
            nodes.push(node);
        }
        size.height += self.below;
        layout::Node::with_children(size, nodes)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        operation.traverse(&mut |operation| {
            let parts = self.parts.iter_mut().zip(&mut tree.children).zip(layout.children());
            for ((part, tree), layout) in parts {
                part.as_widget_mut().operate(tree, layout, renderer, operation);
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
        for (index, heading, content) in pairs(layout) {
            let away = stays(heading.bounds(), content.bounds(), viewport);
            let (seen, on) = (*viewport - away, cursor - away);
            self.parts[index].as_widget_mut().update(
                &mut tree.children[index], event, heading, on, renderer, clipboard, shell, &seen,
            );
            let on = behind(cursor, heading.bounds() + away);
            self.parts[index + 1].as_widget_mut().update(
                &mut tree.children[index + 1], event, content, on, renderer, clipboard, shell, viewport,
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
        let under = pairs(layout).map(|(index, heading, content)| {
            let away = stays(heading.bounds(), content.bounds(), viewport);
            let place = heading.bounds() + away;
            let part = |index: usize, layout, cursor, seen: &Rectangle| {
                let widget = self.parts[index].as_widget();
                widget.mouse_interaction(&tree.children[index], layout, cursor, seen, renderer)
            };
            if cursor.is_over(place) {
                return part(index, heading, cursor - away, &(*viewport - away));
            }
            part(index + 1, content, cursor, viewport)
        });
        under.max().unwrap_or_default()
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
        for (index, heading, content) in pairs(layout) {
            let away = stays(heading.bounds(), content.bounds(), viewport);
            let place = heading.bounds() + away;
            if content.bounds().intersects(viewport) {
                let on = behind(cursor, place);
                let widget = self.parts[index + 1].as_widget();
                widget.draw(&tree.children[index + 1], renderer, theme, style, content, on, viewport);
            }
            let Some(seen) = place.intersection(viewport) else {
                continue;
            };
            let draw = |renderer: &mut Renderer| {
                renderer.with_translation(away, |renderer| {
                    let widget = self.parts[index].as_widget();
                    let (on, seen) = (cursor - away, *viewport - away);
                    widget.draw(&tree.children[index], renderer, theme, style, heading, on, &seen);
                });
            };
            // Over its lines.
            if away.y > 0.0 { renderer.with_layer(seen, draw) } else { draw(renderer) }
        }
    }
}

/// How long the mark takes to get to the chosen one.
const SLIDE: Duration = Duration::from_millis(220);

struct Segments<'a, Message> {
    options: Vec<Element<'a, Message>>,
    chosen: usize,
    mark: Color,
    moves: bool,
}

/// Where the mark starts and how wide it is.
type Span = (f32, f32);

struct Mark {
    chosen: usize,
    /// `None`: it was not laid out yet.
    to: Option<Span>,
    now: Span,
    from: Span,
    begins: bool,
    start: Option<Instant>,
}

impl Mark {
    /// `chosen` is laid out at `to`.
    fn turn(&mut self, chosen: usize, to: Span, moves: bool) {
        let another = std::mem::replace(&mut self.chosen, chosen) != chosen;
        if self.to.replace(to).is_none() || !moves {
            (self.begins, self.start) = (false, None);
            self.now = to;
        } else if another {
            (self.from, self.begins, self.start) = (self.now, true, None);
        } else if !self.begins && self.start.is_none() {
            self.now = to;
        }
    }

    /// Goes on to `now`; whether it changed.
    fn advance(&mut self, now: Instant) -> bool {
        if std::mem::take(&mut self.begins) {
            self.start = Some(now);
        }
        let (Some(start), Some(to)) = (self.start, self.to) else {
            return false;
        };
        let passed = now.saturating_duration_since(start).as_secs_f32() / SLIDE.as_secs_f32();
        let done = eased_out(passed.min(1.0));
        let between = |from: f32, to: f32| from + (to - from) * done;
        self.now = (between(self.from.0, to.0), between(self.from.1, to.1));
        if passed >= 1.0 {
            self.now = to;
            self.start = None;
        }
        true
    }
}

/// `options` in a row, with a `mark` behind the `chosen` one that slides to the next.
pub(super) fn segments<'a, Message: 'a>(
    options: Vec<Element<'a, Message>>,
    chosen: usize,
    mark: Color,
    moves: bool,
) -> Element<'a, Message> {
    Element::new(Segments { options, chosen, mark, moves })
}

impl<Message> Widget<Message, Theme, Renderer> for Segments<'_, Message> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<Mark>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(Mark {
            chosen: self.chosen,
            to: None,
            now: (0.0, 0.0),
            from: (0.0, 0.0),
            begins: false,
            start: None,
        })
    }

    fn children(&self) -> Vec<Tree> {
        self.options.iter().map(Tree::new).collect()
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(&self.options);
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Shrink, Length::Shrink)
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let mut size = Size::ZERO;
        let mut nodes = Vec::with_capacity(self.options.len());
        for (option, tree) in self.options.iter_mut().zip(&mut tree.children) {
            let node = option.as_widget_mut().layout(tree, renderer, &limits.loose());
            let node = node.move_to(Point::new(size.width, 0.0));
            size.width += node.size().width;
            size.height = size.height.max(node.size().height);
            nodes.push(node);
        }
        if let Some(chosen) = nodes.get(self.chosen).map(layout::Node::bounds) {
            let mark = tree.state.downcast_mut::<Mark>();
            mark.turn(self.chosen, (chosen.x, chosen.width), self.moves);
        }
        layout::Node::with_children(size, nodes)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        operation.traverse(&mut |operation| {
            let options = self.options.iter_mut().zip(&mut tree.children).zip(layout.children());
            for ((option, tree), layout) in options {
                option.as_widget_mut().operate(tree, layout, renderer, operation);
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
            && tree.state.downcast_mut::<Mark>().advance(*now)
        {
            shell.request_redraw_at(*now + SHORT_FRAME);
        }
        let options = self.options.iter_mut().zip(&mut tree.children).zip(layout.children());
        for ((option, tree), layout) in options {
            let option = option.as_widget_mut();
            option.update(tree, event, layout, cursor, renderer, clipboard, shell, viewport);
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
        let options = self.options.iter().zip(&tree.children).zip(layout.children());
        let on = options.map(|((option, tree), layout)| {
            option.as_widget().mouse_interaction(tree, layout, cursor, viewport, renderer)
        });
        on.max().unwrap_or_default()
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
        let bounds = layout.bounds();
        let (x, width) = tree.state.downcast_ref::<Mark>().now;
        let mark = Rectangle { x: bounds.x + x, width, ..bounds };
        let quad = renderer::Quad {
            bounds: mark,
            border: Border { ..border::rounded(RADIUS_MD) },
            ..renderer::Quad::default()
        };
        renderer.fill_quad(quad, self.mark);
        let options = self.options.iter().zip(&tree.children).zip(layout.children());
        for ((option, tree), layout) in options {
            option.as_widget().draw(tree, renderer, theme, style, layout, cursor, viewport);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn s4_a_heading_stays_until_the_next_one_pushes_it() {
        let heading = Rectangle::new(Point::new(0.0, 100.0), Size::new(300.0, 30.0));
        let content = Rectangle::new(Point::new(0.0, 130.0), Size::new(900.0, 200.0));
        let away = |x, y| {
            let seen = Rectangle::new(Point::new(x, y), Size::new(300.0, 400.0));
            stays(heading, content, &seen)
        };
        assert_eq!(away(0.0, 0.0), Vector::new(0.0, 0.0));
        assert_eq!(away(50.0, 180.0), Vector::new(50.0, 80.0));
        assert_eq!(away(0.0, 320.0), Vector::new(0.0, 200.0), "its end pushes it");
    }

    #[test]
    fn s4_the_mark_slides_only_to_another_one() {
        let now = Instant::now();
        let mut mark = Mark {
            chosen: 0,
            to: None,
            now: (0.0, 0.0),
            from: (0.0, 0.0),
            begins: false,
            start: None,
        };
        mark.turn(0, (0.0, 50.0), true);
        assert!(mark.now == (0.0, 50.0) && !mark.advance(now), "it is there at first");
        mark.turn(1, (50.0, 80.0), true);
        assert!(mark.advance(now) && mark.now == (0.0, 50.0));
        assert!(mark.advance(now + SLIDE / 2) && mark.now.0 > 25.0 && mark.now.0 < 50.0);
        assert!(mark.advance(now + SLIDE) && !mark.advance(now + SLIDE));
        assert_eq!(mark.now, (50.0, 80.0));
        mark.turn(0, (0.0, 50.0), false);
        assert!(mark.now == (0.0, 50.0) && !mark.advance(now), "with less motion, at once");
    }
}
