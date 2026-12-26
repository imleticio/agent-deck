//! What a row says at its end gives way to its actions: with the pointer on the row it is not drawn, and
//! its place is kept.

use std::cell::Cell;
use std::rc::Rc;

use iced::advanced::widget::{Operation, Tree};
use iced::advanced::{Clipboard, Layout, Shell, Widget, layout, mouse, overlay, renderer};
use iced::{Element, Event, Length, Rectangle, Renderer, Size, Theme, Vector};

/// Whether the pointer is on the row: told as the row is drawn, before what is inside.
pub(crate) type Over = Rc<Cell<bool>>;

enum Part {
    Row,
    End,
}

struct GiveWay<'a, Message> {
    content: Element<'a, Message>,
    over: Over,
    part: Part,
}

/// The row that has an [`end`] in it.
pub(crate) fn row<'a, Message: 'a>(
    content: impl Into<Element<'a, Message>>,
    over: Over,
) -> Element<'a, Message> {
    Element::new(GiveWay { content: content.into(), over, part: Part::Row })
}

/// What is not seen with the pointer on its [`row`].
pub(crate) fn end<'a, Message: 'a>(
    content: impl Into<Element<'a, Message>>,
    over: Over,
) -> Element<'a, Message> {
    Element::new(GiveWay { content: content.into(), over, part: Part::End })
}

impl<Message> Widget<Message, Theme, Renderer> for GiveWay<'_, Message> {
    fn size(&self) -> Size<Length> {
        self.content.as_widget().size()
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.content));
    }

    fn layout(&mut self, tree: &mut Tree, renderer: &Renderer, limits: &layout::Limits) -> layout::Node {
        let content = self.content.as_widget_mut().layout(&mut tree.children[0], renderer, limits);
        layout::Node::with_children(content.size(), vec![content])
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        let content = self.content.as_widget_mut();
        content.operate(&mut tree.children[0], inside(layout), renderer, operation);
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
        content.update(tree, event, inside(layout), cursor, renderer, clipboard, shell, viewport);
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
        content.mouse_interaction(&tree.children[0], inside(layout), cursor, viewport, renderer)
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
        match self.part {
            Part::Row => self.over.set(cursor.is_over(layout.bounds())),
            Part::End if self.over.get() => return,
            Part::End => {}
        }
        let content = self.content.as_widget();
        content.draw(&tree.children[0], renderer, theme, style, inside(layout), cursor, viewport);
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
        content.overlay(&mut tree.children[0], inside(layout), renderer, viewport, translation)
    }
}

fn inside(layout: Layout<'_>) -> Layout<'_> {
    layout.children().next().expect("it has its content")
}
