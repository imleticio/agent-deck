//! A text field that leaves the shortcuts alone. iced's writes the letter of any Cmd shortcut it
//! does not know, so Cmd+N would write `n` in place of what is selected and open nothing.

use iced::advanced::widget::{Operation, Tree, tree};
use iced::advanced::{Clipboard, Layout, Shell, Widget, layout, mouse, overlay, renderer};
use iced::{Element, Event, Length, Rectangle, Renderer, Size, Theme, Vector, keyboard};

struct FieldKeys<'a, Message> {
    field: Element<'a, Message>,
    /// The events it does not get.
    passes: fn(&Event) -> bool,
    /// What it says of the events that it takes before the field.
    says: fn(&Event) -> Option<Message>,
}

/// `field`, that only gets the Cmd shortcuts that are its own; the others go on to
/// [`shortcut`](crate::shortcut).
pub(crate) fn field_keys<'a, Message: 'a>(
    field: impl Into<Element<'a, Message>>,
) -> Element<'a, Message> {
    Element::new(FieldKeys {
        field: field.into(),
        passes: is_not_its_own,
        says: |_| None,
    })
}

/// The fields of a dialog: as [`field_keys`], and `says` gets the keys that are of the dialog first, as Tab
/// and Esc.
pub(crate) fn dialog_keys<'a, Message: 'a>(
    fields: impl Into<Element<'a, Message>>,
    says: fn(&Event) -> Option<Message>,
) -> Element<'a, Message> {
    Element::new(FieldKeys { field: fields.into(), passes: is_not_its_own, says })
}

/// The message field, which does not repeat Enter nor Esc: held, the key that closed a menu over it
/// would then send its text or stop the agent.
pub(crate) fn message_field<'a, Message: 'a>(
    field: impl Into<Element<'a, Message>>,
) -> Element<'a, Message> {
    Element::new(FieldKeys {
        field: field.into(),
        passes: is_repeated,
        says: |_| None,
    })
}

fn is_repeated(event: &Event) -> bool {
    use keyboard::key::Named;
    let Event::Keyboard(keyboard::Event::KeyPressed {
        key: keyboard::Key::Named(key),
        modifiers,
        repeat: true,
        ..
    }) = event
    else {
        return false;
    };
    // Shift+Enter breaks the line.
    *key == Named::Escape || (*key == Named::Enter && !modifiers.shift())
}

/// A letter with Cmd that does not select, copy, cut or paste.
pub(crate) fn is_not_its_own(event: &Event) -> bool {
    let Event::Keyboard(keyboard::Event::KeyPressed {
        key,
        physical_key,
        modifiers,
        ..
    }) = event
    else {
        return false;
    };
    modifiers.command()
        && matches!(key, keyboard::Key::Character(_))
        && !matches!(key.to_latin(*physical_key), Some('a' | 'c' | 'x' | 'v'))
}

impl<Message> Widget<Message, Theme, Renderer> for FieldKeys<'_, Message> {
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
        if let Some(message) = (self.says)(event) {
            shell.publish(message);
            return shell.capture_event();
        }
        if !(self.passes)(event) {
            self.field.as_widget_mut().update(
                tree, event, layout, cursor, renderer, clipboard, shell, viewport,
            );
        }
    }

    // The rest is the field's.

    fn size(&self) -> Size<Length> {
        self.field.as_widget().size()
    }

    fn size_hint(&self) -> Size<Length> {
        self.field.as_widget().size_hint()
    }

    fn tag(&self) -> tree::Tag {
        self.field.as_widget().tag()
    }

    fn state(&self) -> tree::State {
        self.field.as_widget().state()
    }

    fn children(&self) -> Vec<Tree> {
        self.field.as_widget().children()
    }

    fn diff(&self, tree: &mut Tree) {
        self.field.as_widget().diff(tree);
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        self.field.as_widget_mut().layout(tree, renderer, limits)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        self.field.as_widget_mut().operate(tree, layout, renderer, operation);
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
        let field = self.field.as_widget();
        field.draw(tree, renderer, theme, style, layout, cursor, viewport);
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        let field = self.field.as_widget();
        field.mouse_interaction(tree, layout, cursor, viewport, renderer)
    }

    fn overlay<'a>(
        &'a mut self,
        tree: &'a mut Tree,
        layout: Layout<'a>,
        renderer: &Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'a, Message, Theme, Renderer>> {
        let field = self.field.as_widget_mut();
        field.overlay(tree, layout, renderer, viewport, translation)
    }
}
