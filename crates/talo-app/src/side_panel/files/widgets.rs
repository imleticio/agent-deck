//! What is around the lists and the text of the files: who has the keyboard, and how something else
//! takes the place of what was there.

use std::time::{Duration, Instant};

use iced::advanced::widget::operation::{Focusable, Outcome, black_box, focusable};
use iced::advanced::widget::{Id, Operation, Tree, operate, tree};
use iced::advanced::{Clipboard, Layout, Renderer as _, Shell, Widget, layout, mouse, overlay, renderer};
use iced::keyboard::{self, key::Named};
use iced::{Color, Element, Event, Length, Rectangle, Renderer, Size, Task, Theme, Vector, window};

use crate::motion::SHORT_FRAME;

/// What the keyboard does in the files.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    Up,
    Down,
    /// These four are the field's while it has the keyboard.
    Left,
    Right,
    Home,
    End,
    Enter,
    Escape,
}

fn key_of(event: &Event) -> Option<(Key, bool)> {
    let Event::Keyboard(keyboard::Event::KeyPressed {
        key: keyboard::Key::Named(key),
        modifiers,
        repeat,
        ..
    }) = event
    else {
        return None;
    };
    let key = match key {
        Named::ArrowUp => Key::Up,
        Named::ArrowDown => Key::Down,
        Named::ArrowLeft => Key::Left,
        Named::ArrowRight => Key::Right,
        Named::Home => Key::Home,
        Named::End => Key::End,
        Named::Enter => Key::Enter,
        Named::Escape => Key::Escape,
        _ => return None,
    };
    modifiers.is_empty().then_some((key, *repeat))
}

/// Gives the keyboard to `id`, if nothing before it in the window has it.
pub(super) fn focus_if_free<T: Send + 'static>(id: &'static str) -> Task<T> {
    struct Offer {
        to: Id,
        taken: bool,
    }

    impl<T> Operation<T> for Offer {
        fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation<T>)) {
            operate(self);
        }

        fn focusable(&mut self, id: Option<&Id>, _: Rectangle, state: &mut dyn Focusable) {
            if id == Some(&self.to) && !self.taken {
                state.focus();
            }
            self.taken |= state.is_focused();
        }
    }

    operate(Offer { to: Id::new(id), taken: false })
}

struct Keys<'a, Message> {
    content: Element<'a, Message>,
    id: Id,
    field: Id,
    /// It has the keyboard for itself.
    text: Id,
    escapes: bool,
    on_key: Box<dyn Fn(Key) -> Message + 'a>,
    on_ready: Option<Message>,
}

/// `content` with the keyboard once it is clicked, or while its `field` has it, but not while its `text`
/// does. Esc is only told if it
/// `escapes` from something; otherwise it leaves the keyboard. `on_ready` is told once it is on screen,
/// where the keyboard can be given to it.
pub(super) fn keys<'a, Message: 'a>(
    content: impl Into<Element<'a, Message>>,
    id: &'static str,
    [field, text]: [&'static str; 2],
    escapes: bool,
    on_key: impl Fn(Key) -> Message + 'a,
    on_ready: Option<Message>,
) -> Element<'a, Message> {
    Element::new(Keys {
        content: content.into(),
        id: Id::new(id),
        field: Id::new(field),
        text: Id::new(text),
        escapes,
        on_key: Box::new(on_key),
        on_ready,
    })
}

#[derive(Default)]
struct Focus(bool);

impl Focusable for Focus {
    fn is_focused(&self) -> bool {
        self.0
    }

    fn focus(&mut self) {
        self.0 = true;
    }

    fn unfocus(&mut self) {
        self.0 = false;
    }
}

impl<Message> Keys<'_, Message> {
    /// Whether the widget `id` inside has the keyboard.
    fn has_it(&mut self, id: Id, tree: &mut Tree, layout: Layout<'_>, renderer: &Renderer) -> bool {
        let mut ask = focusable::is_focused(id);
        let content = self.content.as_widget_mut();
        content.operate(&mut tree.children[0], layout, renderer, &mut black_box(&mut ask));
        matches!(ask.finish(), Outcome::Some(true))
    }
}

impl<Message> Widget<Message, Theme, Renderer> for Keys<'_, Message> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<Focus>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(Focus::default())
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.content));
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
        let focus = tree.state.downcast_mut::<Focus>();
        operation.focusable(Some(&self.id), layout.bounds(), focus);
        let content = self.content.as_widget_mut();
        content.operate(&mut tree.children[0], layout, renderer, operation);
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
        if let Event::Window(window::Event::RedrawRequested(_)) = event
            && let Some(ready) = self.on_ready.take()
        {
            shell.publish(ready);
        }
        if let Some((key, repeated)) = key_of(event).filter(|_| !shell.is_event_captured()) {
            let mine = tree.state.downcast_ref::<Focus>().0;
            let in_field = !mine && self.has_it(self.field.clone(), tree, layout, renderer);
            let is_told = match key {
                Key::Up | Key::Down | Key::Enter => mine || in_field,
                Key::Left | Key::Right | Key::Home | Key::End => mine,
                Key::Escape => (mine || in_field) && self.escapes,
            };
            if is_told {
                // Held, Esc would go on to what is behind.
                if !(repeated && matches!(key, Key::Escape | Key::Enter)) {
                    shell.publish((self.on_key)(key));
                }
                return shell.capture_event();
            }
            if key == Key::Escape && mine {
                tree.state.downcast_mut::<Focus>().0 = false;
                return shell.capture_event();
            }
        }
        let content = self.content.as_widget_mut();
        let child = &mut tree.children[0];
        content.update(child, event, layout, cursor, renderer, clipboard, shell, viewport);
        if let Event::Mouse(mouse::Event::ButtonPressed(_)) = event {
            let taken = [self.field.clone(), self.text.clone()]
                .into_iter()
                .any(|id| self.has_it(id, tree, layout, renderer));
            tree.state.downcast_mut::<Focus>().0 = cursor.is_over(layout.bounds()) && !taken;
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

/// How long something takes to appear in the place of something else.
const ARRIVAL: Duration = Duration::from_millis(180);

struct Arrival<'a, Message> {
    content: Element<'a, Message>,
    key: (u64, u64),
    behind: Color,
    moves: bool,
}

/// `content` on `behind`. With another `key` it is something else: it starts anew, without the scroll of
/// what was there, and appears little by little if it `moves`.
pub(super) fn arrival<'a, Message: 'a>(
    content: impl Into<Element<'a, Message>>,
    key: (u64, u64),
    behind: Color,
    moves: bool,
) -> Element<'a, Message> {
    Element::new(Arrival { content: content.into(), key, behind, moves })
}

struct Veil {
    key: (u64, u64),
    begins: bool,
    start: Option<Instant>,
    /// How much it covers, from 1 to 0.
    left: f32,
}

impl Veil {
    fn follow(&mut self, key: (u64, u64), moves: bool) -> bool {
        let another = self.key != key;
        if another {
            *self = Self { key, begins: true, start: None, left: 1.0 };
        }
        if !moves {
            *self = Self { key, begins: false, start: None, left: 0.0 };
        }
        another
    }

    /// Goes on to `now`; whether it needs another frame.
    fn advance(&mut self, now: Instant) -> bool {
        if std::mem::take(&mut self.begins) {
            self.start = Some(now);
        }
        let Some(start) = self.start else {
            return false;
        };
        let passed = now.saturating_duration_since(start).as_secs_f32() / ARRIVAL.as_secs_f32();
        self.left = (1.0 - passed).max(0.0).powi(2);
        if passed >= 1.0 {
            self.start = None;
        }
        self.start.is_some()
    }
}

impl<Message> Widget<Message, Theme, Renderer> for Arrival<'_, Message> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<Veil>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(Veil { key: self.key, begins: false, start: None, left: 0.0 })
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }

    fn diff(&self, tree: &mut Tree) {
        if tree.state.downcast_mut::<Veil>().follow(self.key, self.moves) {
            tree.children = vec![Tree::new(&self.content)];
        } else {
            tree.diff_children(std::slice::from_ref(&self.content));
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
        let content = self.content.as_widget_mut();
        content.operate(&mut tree.children[0], layout, renderer, operation);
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
            && tree.state.downcast_mut::<Veil>().advance(*now)
        {
            shell.request_redraw_at(*now + SHORT_FRAME);
        }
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
        let left = tree.state.downcast_ref::<Veil>().left;
        if let Some(seen) = layout.bounds().intersection(viewport).filter(|_| left > 0.0) {
            renderer.with_layer(seen, |renderer| {
                let quad = renderer::Quad { bounds: seen, ..renderer::Quad::default() };
                renderer.fill_quad(quad, self.behind.scale_alpha(left));
            });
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
        let content = self.content.as_widget_mut();
        content.overlay(&mut tree.children[0], layout, renderer, viewport, translation)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn s5_something_else_appears_little_by_little_and_only_then() {
        let mut veil = Veil { key: (1, 1), begins: false, start: None, left: 0.0 };
        let now = Instant::now();
        assert!(!veil.follow((1, 1), true) && !veil.advance(now), "at rest there are no frames");
        assert!(veil.follow((1, 2), true));
        assert!(veil.advance(now) && veil.left == 1.0);
        assert!(veil.advance(now + ARRIVAL / 2) && veil.left < 0.5);
        assert!(!veil.advance(now + ARRIVAL) && veil.left == 0.0);
        assert!(veil.follow((1, 3), false) && !veil.advance(now), "with less motion, at once");
        assert_eq!(veil.left, 0.0);
    }
}
