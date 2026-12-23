//! A label with a note after it, as `Ran cargo test · failed`. A row of iced gives its width to the
//! label first, so the note of a long one would be cut; here the label is.

use iced::advanced::widget::{Operation, Tree};
use iced::advanced::{Layout, Widget, layout, mouse, renderer};
use iced::{Element, Fill, Length, Point, Rectangle, Renderer, Shrink, Size, Theme};

/// Both are only drawn: they get no events.
struct Tail<'a, Message> {
    label_and_note: [Element<'a, Message>; 2],
    spacing: f32,
}

pub(crate) fn tail<'a, Message: 'a>(
    label: impl Into<Element<'a, Message>>,
    note: impl Into<Element<'a, Message>>,
    spacing: f32,
) -> Element<'a, Message> {
    Element::new(Tail {
        label_and_note: [label.into(), note.into()],
        spacing,
    })
}

impl<Message> Widget<Message, Theme, Renderer> for Tail<'_, Message> {
    fn size(&self) -> Size<Length> {
        Size::new(Fill, Shrink)
    }

    fn children(&self) -> Vec<Tree> {
        self.label_and_note.iter().map(Tree::new).collect()
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(&self.label_and_note);
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let [label, note] = &mut self.label_and_note;
        let limits = limits.loose();
        let note = note
            .as_widget_mut()
            .layout(&mut tree.children[1], renderer, &limits);
        let taken = note.size().width + self.spacing;
        let label = label.as_widget_mut().layout(
            &mut tree.children[0],
            renderer,
            &limits.shrink(Size::new(taken, 0.0)),
        );
        let after = Point::new(label.size().width + self.spacing, 0.0);
        let height = label.size().height.max(note.size().height);
        layout::Node::with_children(
            Size::new(limits.max().width, height),
            vec![label, note.move_to(after)],
        )
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        operation.container(None, layout.bounds());
        operation.traverse(&mut |operation| {
            let children = self.label_and_note.iter_mut().zip(&mut tree.children);
            for ((child, tree), layout) in children.zip(layout.children()) {
                child
                    .as_widget_mut()
                    .operate(tree, layout, renderer, operation);
            }
        });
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
        let children = self.label_and_note.iter().zip(&tree.children);
        for ((child, tree), layout) in children.zip(layout.children()) {
            // The label is cut where its place ends.
            if let Some(seen) = layout.bounds().intersection(viewport) {
                child
                    .as_widget()
                    .draw(tree, renderer, theme, style, layout, cursor, &seen);
            }
        }
    }
}
