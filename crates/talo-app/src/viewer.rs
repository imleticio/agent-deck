//! An image of a message, large over the window (HU #48). It grows from its thumbnail and goes back to
//! it: meanwhile its place there is empty, as if it were the same one.

use std::time::{Duration, Instant};

use iced::advanced::image::{Handle, Image, Renderer as _};
use iced::advanced::renderer::Quad;
use iced::advanced::widget::operation::{Outcome, Scrollable};
use iced::advanced::widget::{Id, Operation, Tree, tree};
use iced::advanced::{Clipboard, Layout, Renderer as _, Shell, Widget, layout, mouse, renderer};
use iced::widget::operation;
use iced::{Color, Element, Length, Rectangle, Renderer, Size, Task, Theme, Vector, border, window};

use crate::attachments::{Origin, Picture, decode};
use crate::motion::{SHORT_FRAME, eased_out};
use crate::theme::{Palette, RADIUS_XL};
use crate::{App, FIELD, Message, off_thread, styles};

const OPENING: Duration = Duration::from_millis(420);
const CLOSING: Duration = Duration::from_millis(300);
/// What stays free around it: at the top are the window's buttons.
const MARGIN: f32 = 52.0;
/// How dark the window behind it gets.
const SHADE: f32 = 0.82;
/// Its size as it comes without a thumbnail on screen.
const FAR: f32 = 0.92;
const RADIUS: f32 = 10.0;

/// Which image.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum What {
    /// One of the message field, by its id.
    Field(u64),
    /// The `index`th of a message.
    Sent {
        conversation_id: String,
        sequence: i64,
        index: usize,
    },
}

impl What {
    /// The id of its thumbnail.
    pub(crate) fn id(&self) -> Id {
        Id::from(match self {
            What::Field(id) => format!("image-{id}"),
            What::Sent {
                conversation_id,
                sequence,
                index,
            } => format!("image-{conversation_id}-{sequence}-{index}"),
        })
    }
}

#[derive(Debug, Clone)]
pub enum Event {
    /// A click on a thumbnail.
    Open(What),
    /// Where the thumbnail is on the window, if it is seen.
    Found(What, Option<Rectangle>),
    /// The whole image was decoded.
    Decoded(What, Option<Handle>),
    /// A click, or Esc.
    Close,
    /// Where it goes back to.
    Closing(Option<Rectangle>),
    /// It is back.
    Closed,
}

pub(crate) struct Viewer {
    what: What,
    picture: Picture,
    whole: Option<Handle>,
    place: Option<Rectangle>,
    opened: Instant,
    /// Since when it closes, and how open it was.
    closing: Option<(Instant, f32)>,
}

impl Viewer {
    /// How open it is at `now`, from 0 to 1.
    fn open_at(&self, now: Instant) -> f32 {
        let done = |since: Instant, whole: Duration| {
            let passed = now.saturating_duration_since(since).as_secs_f32();
            eased_out((passed / whole.as_secs_f32()).min(1.0))
        };
        match self.closing {
            Some((since, from)) => from * (1.0 - done(since, CLOSING)),
            None => done(self.opened, OPENING),
        }
    }

    fn is_moving(&self, now: Instant) -> bool {
        let (since, whole) = match self.closing {
            Some((since, _)) => (since, CLOSING),
            None => (self.opened, OPENING),
        };
        now.saturating_duration_since(since) < whole
    }
}

impl App {
    /// Whether an image is seen large, or is still coming or going.
    pub fn has_viewer(&self) -> bool {
        self.viewer.is_some()
    }

    /// Whether it is there and stays.
    pub(crate) fn is_viewing(&self) -> bool {
        self.viewer.as_ref().is_some_and(|viewer| viewer.closing.is_none())
    }

    /// Whether the thumbnail of `what` leaves its place empty.
    pub(crate) fn is_out(&self, what: &What) -> bool {
        let viewer = self.viewer.as_ref();
        viewer.is_some_and(|viewer| viewer.what == *what && viewer.place.is_some())
    }

    fn picture(&self, what: &What) -> Option<&Picture> {
        match what {
            What::Field(id) => self.attachments.picture(*id),
            What::Sent {
                conversation_id,
                sequence,
                index,
            } => {
                let chat = self.chat.as_ref().filter(|chat| chat.conversation.id == *conversation_id)?;
                chat.pictures.get(sequence)?.get(*index)
            }
        }
    }

    pub(crate) fn viewer_event(&mut self, event: Event) -> Task<Message> {
        match event {
            Event::Open(what) => {
                if self.has_dialog() || self.viewer.is_some() {
                    return Task::none();
                }
                find(what.id()).map(move |place| Message::Viewer(Event::Found(what.clone(), place)))
            }
            Event::Found(what, place) => {
                let picture = self.picture(&what).filter(|picture| picture.preview.is_some());
                let Some(picture) = picture.filter(|_| self.viewer.is_none()).cloned() else {
                    return Task::none();
                };
                let origin = picture.origin.clone();
                let opened = Instant::now();
                self.viewer = Some(Viewer {
                    what: what.clone(),
                    picture,
                    whole: None,
                    place,
                    opened: if self.moves() { opened } else { opened - OPENING },
                    closing: None,
                });
                let decoding = off_thread(move || match origin {
                    Origin::Sent(image) => decode(image.bytes()),
                    Origin::File(file) => decode(&std::fs::read(file).ok()?),
                });
                let decoding = Task::perform(decoding, move |whole| {
                    Message::Viewer(Event::Decoded(what.clone(), whole.flatten()))
                });
                Task::batch([self.release_keyboard(), decoding])
            }
            Event::Decoded(what, whole) => {
                if let Some(viewer) = self.viewer.as_mut().filter(|viewer| viewer.what == what) {
                    viewer.whole = whole;
                }
                Task::none()
            }
            Event::Close => match &self.viewer {
                Some(viewer) if viewer.closing.is_none() => {
                    find(viewer.what.id()).map(|place| Message::Viewer(Event::Closing(place)))
                }
                _ => Task::none(),
            },
            Event::Closing(place) => {
                let moves = self.moves();
                if let Some(viewer) = self.viewer.as_mut().filter(|viewer| viewer.closing.is_none()) {
                    let now = Instant::now();
                    viewer.closing = Some((now, viewer.open_at(now)));
                    viewer.place = place;
                }
                if !moves {
                    self.viewer = None;
                }
                operation::focus(FIELD)
            }
            Event::Closed => {
                self.viewer = None;
                Task::none()
            }
        }
    }

    pub(crate) fn viewer_view(&self) -> Option<Element<'_, Message>> {
        self.viewer.as_ref().map(|viewer| Element::new(Zoom { viewer }))
    }
}

/// Draws `handle` covering `bounds`, whose corners are round.
fn cover(renderer: &mut Renderer, handle: &Handle, size: Size, bounds: Rectangle, radius: f32, opacity: f32) {
    let scale = (bounds.width / size.width).max(bounds.height / size.height);
    let size = Size::new(size.width * scale, size.height * scale);
    let corner = bounds.center() - Vector::new(size.width / 2.0, size.height / 2.0);
    let image = Image {
        border_radius: radius.into(),
        ..Image::new(handle).opacity(opacity)
    };
    renderer.draw_image(image, Rectangle::new(corner, size), bounds);
}

/// An image in a box of `size` with a thin edge around it; the box is empty without it.
pub(crate) fn thumbnail<'a, Message: 'a>(
    p: &'static Palette,
    image: Option<(Handle, Size)>,
    size: Size,
    out: bool,
) -> Element<'a, Message> {
    Element::new(Thumbnail { p, image, size, out })
}

struct Thumbnail {
    p: &'static Palette,
    image: Option<(Handle, Size)>,
    size: Size,
    out: bool,
}

impl<Message> Widget<Message, Theme, Renderer> for Thumbnail {
    fn size(&self) -> Size<Length> {
        Size::new(self.size.width.into(), self.size.height.into())
    }

    fn layout(&mut self, _: &mut Tree, _: &Renderer, limits: &layout::Limits) -> layout::Node {
        // In a narrow window it is smaller, and as wide for its height.
        let width = self.size.width.min(limits.max().width);
        layout::Node::new(Size::new(width, self.size.height * width / self.size.width))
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
        if self.out {
            return;
        }
        let bounds = layout.bounds();
        let radius = RADIUS_XL.min(bounds.height / 4.0);
        // Images are drawn over what else there is in their layer: the edge is behind it.
        let edge = Quad {
            bounds: bounds.expand(1.0),
            border: border::rounded(radius + 1.0),
            ..Quad::default()
        };
        let p = self.p;
        let tone = if self.image.is_some() { 0.16 } else { 0.05 };
        renderer.fill_quad(edge, styles::mix(p.background, p.foreground, tone));
        if let Some((handle, size)) = &self.image {
            cover(renderer, handle, *size, bounds, radius, 1.0);
        }
    }
}

/// The image over the window. A click anywhere closes it.
struct Zoom<'a> {
    viewer: &'a Viewer,
}

/// The time of the last frame, and whether it said that it is back.
struct Clock(Instant, bool);

/// Where an image of `size` pixels is seen whole; a small one is not blown up.
fn whole_place(size: Size, window: Rectangle) -> Rectangle {
    let free = |side: f32| (side - 2.0 * MARGIN).max(1.0);
    let scale = (free(window.width) / size.width).min(free(window.height) / size.height).min(1.0);
    let size = Size::new(size.width * scale, size.height * scale);
    Rectangle::new(window.center() - Vector::new(size.width / 2.0, size.height / 2.0), size)
}

fn between(from: Rectangle, to: Rectangle, done: f32) -> Rectangle {
    let mix = |from: f32, to: f32| from + (to - from) * done;
    Rectangle {
        x: mix(from.x, to.x),
        y: mix(from.y, to.y),
        width: mix(from.width, to.width),
        height: mix(from.height, to.height),
    }
}

impl Widget<Message, Theme, Renderer> for Zoom<'_> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<Clock>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(Clock(Instant::now(), false))
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Fill)
    }

    fn layout(&mut self, _: &mut Tree, _: &Renderer, limits: &layout::Limits) -> layout::Node {
        layout::atomic(limits, Length::Fill, Length::Fill)
    }

    fn operate(&mut self, _: &mut Tree, layout: Layout<'_>, _: &Renderer, operation: &mut dyn Operation) {
        operation.container(Some(&Id::new("viewer")), layout.bounds());
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &iced::Event,
        _: Layout<'_>,
        _: mouse::Cursor,
        _: &Renderer,
        _: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        _: &Rectangle,
    ) {
        match event {
            iced::Event::Window(window::Event::RedrawRequested(now)) => {
                let clock = tree.state.downcast_mut::<Clock>();
                clock.0 = *now;
                if self.viewer.is_moving(*now) {
                    shell.request_redraw_at(*now + SHORT_FRAME);
                } else if self.viewer.closing.is_some() && !clock.1 {
                    clock.1 = true;
                    shell.publish(Message::Viewer(Event::Closed));
                }
            }
            iced::Event::Mouse(mouse::Event::ButtonPressed(_)) => {
                shell.publish(Message::Viewer(Event::Close));
                shell.capture_event();
            }
            _ => {}
        }
    }

    fn mouse_interaction(
        &self,
        _: &Tree,
        _: Layout<'_>,
        _: mouse::Cursor,
        _: &Rectangle,
        _: &Renderer,
    ) -> mouse::Interaction {
        mouse::Interaction::Pointer
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        _: &Theme,
        _: &renderer::Style,
        layout: Layout<'_>,
        _: mouse::Cursor,
        _: &Rectangle,
    ) {
        let viewer = self.viewer;
        let window = layout.bounds();
        let open = viewer.open_at(tree.state.downcast_ref::<Clock>().0);
        let shade = Quad {
            bounds: window,
            ..Quad::default()
        };
        renderer.fill_quad(shade, Color { a: SHADE * open, ..Color::BLACK });
        let size = viewer.picture.size;
        let to = whole_place(size, window);
        let (from, opacity) = match viewer.place {
            Some(place) => (place, 1.0),
            None => {
                let size = Size::new(to.width * FAR, to.height * FAR);
                let corner = to.center() - Vector::new(size.width / 2.0, size.height / 2.0);
                (Rectangle::new(corner, size), open)
            }
        };
        let bounds = between(from, to, open);
        let start = RADIUS_XL.min(from.height / 4.0);
        let radius = start + (RADIUS - start) * open;
        if let Some(preview) = &viewer.picture.preview {
            cover(renderer, preview, size, bounds, radius, opacity);
        }
        // The first one stays under it: a large image takes some frames to be there.
        if let Some(whole) = &viewer.whole {
            renderer.with_layer(window, |renderer| {
                cover(renderer, whole, size, bounds, radius, opacity);
            });
        }
    }
}

/// Where the container `id` is on the window; `None` if no part of it is seen.
fn find(id: Id) -> Task<Option<Rectangle>> {
    iced::advanced::widget::operate(Find {
        id,
        found: None,
        seen: Rectangle::INFINITE,
        moved: Vector::ZERO,
    })
}

struct Find {
    id: Id,
    found: Option<Rectangle>,
    /// The part of the window where what is being gone through is seen, and how far it was scrolled.
    seen: Rectangle,
    moved: Vector,
}

impl Operation<Option<Rectangle>> for Find {
    fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation<Option<Rectangle>>)) {
        let (seen, moved) = (self.seen, self.moved);
        operate(self);
        (self.seen, self.moved) = (seen, moved);
    }

    fn container(&mut self, id: Option<&Id>, bounds: Rectangle) {
        let bounds = bounds - self.moved;
        if id == Some(&self.id) && self.seen.intersects(&bounds) {
            self.found = Some(bounds);
        }
    }

    fn scrollable(
        &mut self,
        _: Option<&Id>,
        bounds: Rectangle,
        _: Rectangle,
        translation: Vector,
        _: &mut dyn Scrollable,
    ) {
        self.seen = self.seen.intersection(&(bounds - self.moved)).unwrap_or_default();
        self.moved += translation;
    }

    fn finish(&self) -> Outcome<Option<Rectangle>> {
        Outcome::Some(self.found)
    }
}

#[cfg(test)]
mod tests {
    use iced::Point;

    use super::*;

    #[test]
    fn an_image_is_seen_whole_in_the_middle_and_a_small_one_is_not_blown_up() {
        let window = Rectangle::with_size(Size::new(1000.0, 800.0));
        let large = whole_place(Size::new(2940.0, 1912.0), window);
        assert!((large.width - 896.0).abs() < 0.1 && large.height <= 696.0);
        assert!((large.width / large.height - 2940.0 / 1912.0).abs() < 0.01);
        let small = whole_place(Size::new(100.0, 50.0), window);
        assert_eq!(small, Rectangle::new(Point::new(450.0, 375.0), Size::new(100.0, 50.0)));
    }
}
