//! A menu that floats over the window next to the control that opens it (HU #33); iced has none.

use iced::advanced::widget::{Operation, Tree, tree};
use iced::advanced::{Clipboard, Layout, Shell, Widget, layout, mouse, overlay, renderer};
use iced::keyboard::{self, key};
use iced::{Element, Event, Length, Point, Rectangle, Renderer, Size, Theme, Vector};

use crate::field_keys::is_not_its_own;

/// Between the control and its menu.
const GAP: f32 = 6.0;
/// Between a menu that would not fit after its control and the side of the window.
const SIDE: f32 = 8.0;

/// What the keyboard does to an open menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    Up,
    Down,
    /// Only if the menu wants them; otherwise they are its field's.
    Left,
    Right,
    Enter,
    /// Cmd with a digit, from 1.
    Digit(usize),
    /// Also a click out of the menu.
    Escape,
}

struct Popover<'a, Message> {
    control: Element<'a, Message>,
    menu: Option<Element<'a, Message>>,
    sideways: bool,
    below: bool,
    on_key: fn(Key) -> Message,
}

/// `control` with its `menu` over the window while there is one: above it, or below if there is more
/// room. The menu takes the whole keyboard, but the Cmd shortcuts, and the clicks out of it. With `sideways`, ← and → are [`Key`]s too.
pub(crate) fn popover<'a, Message: 'a>(
    control: impl Into<Element<'a, Message>>,
    menu: Option<Element<'a, Message>>,
    sideways: bool,
    on_key: fn(Key) -> Message,
) -> Element<'a, Message> {
    Element::new(Popover {
        control: control.into(),
        menu,
        sideways,
        below: false,
        on_key,
    })
}

/// As [`popover`], but the menu goes below the control if it has room there.
pub(crate) fn dropdown<'a, Message: 'a>(
    control: impl Into<Element<'a, Message>>,
    menu: Option<Element<'a, Message>>,
    on_key: fn(Key) -> Message,
) -> Element<'a, Message> {
    Element::new(Popover {
        control: control.into(),
        menu,
        sideways: false,
        below: true,
        on_key,
    })
}

impl<Message> Widget<Message, Theme, Renderer> for Popover<'_, Message> {
    fn children(&self) -> Vec<Tree> {
        let menu = self.menu.as_ref().map(Tree::new);
        std::iter::once(Tree::new(&self.control)).chain(menu).collect()
    }

    fn diff(&self, tree: &mut Tree) {
        let children: Vec<_> = std::iter::once(&self.control).chain(&self.menu).collect();
        tree.diff_children(&children);
    }

    fn overlay<'a>(
        &'a mut self,
        tree: &'a mut Tree,
        layout: Layout<'a>,
        renderer: &Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'a, Message, Theme, Renderer>> {
        let [control, menu @ ..] = &mut tree.children[..] else {
            return None;
        };
        if let (Some(menu), [tree]) = (&mut self.menu, menu) {
            return Some(overlay::Element::new(Box::new(Menu {
                menu,
                tree,
                control: layout.bounds() + translation,
                sideways: self.sideways,
                below: self.below,
                on_key: self.on_key,
            })));
        }
        let widget = self.control.as_widget_mut();
        widget.overlay(control, layout, renderer, viewport, translation)
    }

    // The rest is the control's.

    fn tag(&self) -> tree::Tag {
        tree::Tag::stateless()
    }

    fn size(&self) -> Size<Length> {
        self.control.as_widget().size()
    }

    fn size_hint(&self) -> Size<Length> {
        self.control.as_widget().size_hint()
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let control = self.control.as_widget_mut();
        control.layout(&mut tree.children[0], renderer, limits)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        let control = self.control.as_widget_mut();
        control.operate(&mut tree.children[0], layout, renderer, operation);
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
        let tree = &mut tree.children[0];
        self.control.as_widget_mut().update(
            tree, event, layout, cursor, renderer, clipboard, shell, viewport,
        );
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
        let control = self.control.as_widget();
        control.draw(&tree.children[0], renderer, theme, style, layout, cursor, viewport);
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        let control = self.control.as_widget();
        control.mouse_interaction(&tree.children[0], layout, cursor, viewport, renderer)
    }
}

struct Menu<'a, 'b, Message> {
    menu: &'b mut Element<'a, Message>,
    tree: &'b mut Tree,
    /// Where the control is on the window.
    control: Rectangle,
    sideways: bool,
    below: bool,
    on_key: fn(Key) -> Message,
}

impl<Message> overlay::Overlay<Message, Theme, Renderer> for Menu<'_, '_, Message> {
    fn layout(&mut self, renderer: &Renderer, window: Size) -> layout::Node {
        let above = self.control.y - GAP;
        let end = self.control.y + self.control.height + GAP;
        let below = window.height - end;
        let limits = layout::Limits::new(
            Size::ZERO,
            Size::new(window.width, above.max(below).max(0.0)),
        );
        let menu = self.menu.as_widget_mut().layout(self.tree, renderer, &limits);
        let size = menu.size();
        let fits_below = self.below && size.height <= below;
        let y = if !fits_below && (size.height <= above || above >= below) {
            above - size.height
        } else {
            end
        };
        let x = self.control.x.min(window.width - size.width - SIDE).max(0.0);
        menu.move_to(Point::new(x, y))
    }

    fn update(
        &mut self,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
    ) {
        match event {
            Event::Keyboard(keyboard::Event::KeyPressed {
                key,
                physical_key,
                modifiers,
                repeat,
                ..
            }) => {
                let digit = key.to_latin(*physical_key).and_then(|key| key.to_digit(10));
                let pressed = match key {
                    keyboard::Key::Character(_) if *modifiers == keyboard::Modifiers::COMMAND => {
                        digit.filter(|digit| *digit > 0).map(|digit| Key::Digit(digit as usize))
                    }
                    keyboard::Key::Named(key::Named::ArrowLeft) if self.sideways => Some(Key::Left),
                    keyboard::Key::Named(key::Named::ArrowRight) if self.sideways => {
                        Some(Key::Right)
                    }
                    keyboard::Key::Named(key::Named::ArrowUp) => Some(Key::Up),
                    keyboard::Key::Named(key::Named::ArrowDown) => Some(Key::Down),
                    keyboard::Key::Named(key::Named::Enter) => Some(Key::Enter),
                    keyboard::Key::Named(key::Named::Escape) => Some(Key::Escape),
                    _ => None,
                };
                if let Some(pressed) = pressed {
                    let once = matches!(pressed, Key::Enter | Key::Escape | Key::Digit(_));
                    if !repeat || !once {
                        shell.publish((self.on_key)(pressed));
                    }
                    return shell.capture_event();
                }
                if is_not_its_own(event) {
                    return;
                }
            }
            Event::Mouse(mouse::Event::ButtonPressed(_)) if !cursor.is_over(layout.bounds()) => {
                shell.publish((self.on_key)(Key::Escape));
                return shell.capture_event();
            }
            _ => {}
        }
        let window = Rectangle::with_size(Size::INFINITE);
        self.menu.as_widget_mut().update(
            self.tree, event, layout, cursor, renderer, clipboard, shell, &window,
        );
        // Nothing is typed behind it.
        if matches!(event, Event::Keyboard(keyboard::Event::KeyPressed { .. })) {
            shell.capture_event();
        }
    }

    fn operate(
        &mut self,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        let menu = self.menu.as_widget_mut();
        menu.operate(self.tree, layout, renderer, operation);
    }

    fn draw(
        &self,
        renderer: &mut Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
    ) {
        let menu = self.menu.as_widget();
        menu.draw(self.tree, renderer, theme, style, layout, cursor, &layout.bounds());
    }

    fn mouse_interaction(
        &self,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        if !cursor.is_over(layout.bounds()) {
            return mouse::Interaction::None;
        }
        let menu = self.menu.as_widget();
        let window = Rectangle::with_size(Size::INFINITE);
        // Not `None`, or what is behind it would have the mouse.
        menu.mouse_interaction(self.tree, layout, cursor, &window, renderer)
            .max(mouse::Interaction::Idle)
    }
}
