//! What moves besides the ring of a project: the light over the words of a thread at work, the dots of a
//! reply that says nothing yet, my message as it comes in, and the way from a new thread to its chat: the
//! background melts into the next one and the message field goes down to its place. As the ring, they ask for their own next frame and the app is not built again; at
//! rest, there are no frames.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::f32::consts::TAU;
use std::rc::Rc;
use std::sync::LazyLock;
use std::time::{Duration, Instant};

use iced::advanced::image::{Handle, Image, Renderer as _};
use iced::advanced::renderer::Quad;
use iced::advanced::svg::{Renderer as _, Svg};
use iced::advanced::widget::{Operation, Tree, tree};
use iced::advanced::{
    Clipboard, Layout, Renderer as _, Shell, Widget, layout, mouse, overlay, renderer,
};
use iced::widget::container;
use iced::{
    Color, Element, Event, Length, Point, Rectangle, Renderer, Size, Theme, Transformation, Vector, border,
    window,
};

use crate::icons::{self, Icon};
use crate::styles;

/// Every frame draws the whole window, so what goes on and on has only as many as it needs: 12.5 a
/// second.
const FRAME: Duration = Duration::from_millis(80);

/// How many frames passed at `now` and when the next one is: the same for all that moves, also what is
/// built again, so that many move with the frames of one.
pub(crate) fn frame(now: Instant) -> (usize, Instant) {
    static START: LazyLock<Instant> = LazyLock::new(Instant::now);
    let passed = now.saturating_duration_since(*START).as_millis();
    let frames = (passed / FRAME.as_millis()) as u32;
    (frames as usize, *START + FRAME * (frames + 1))
}

const DOT_COUNT: usize = 3;
const DOT: f32 = 5.0;
const DOT_GAP: f32 = 4.0;
/// The frames of a wave over the dots: 1.2 seconds.
const WAVE: usize = 15;

struct Dots {
    color: Color,
    height: f32,
    moves: bool,
}

#[derive(Default)]
struct Frame(usize);

/// Three dots that light up one after the other, in a line `height` high; still unless `moves`.
pub(crate) fn dots<'a, Message: 'a>(color: Color, height: f32, moves: bool) -> Element<'a, Message> {
    Element::new(Dots {
        color,
        height,
        moves,
    })
}

/// How lit dot `index` is in `frame`, from 0.3 to 1.
fn light(frame: usize, index: usize) -> f32 {
    let turn = (frame % WAVE) as f32 / WAVE as f32 - index as f32 * 0.16;
    0.65 + 0.35 * (turn * TAU).sin()
}

impl<Message> Widget<Message, Theme, Renderer> for Dots {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<Frame>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(Frame::default())
    }

    fn size(&self) -> Size<Length> {
        let width = DOT_COUNT as f32 * (DOT + DOT_GAP) - DOT_GAP;
        Size::new(Length::Fixed(width), Length::Fixed(self.height))
    }

    fn layout(&mut self, _: &mut Tree, _: &Renderer, limits: &layout::Limits) -> layout::Node {
        let size = Widget::<Message, Theme, Renderer>::size(self);
        layout::atomic(limits, size.width, size.height)
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        _: mouse::Cursor,
        _: &Renderer,
        _: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        // Scrolled out of sight they stop; what brings them back draws a frame.
        if let Event::Window(window::Event::RedrawRequested(now)) = event
            && self.moves
            && layout.bounds().intersects(viewport)
        {
            let (frame, next) = frame(*now);
            tree.state.downcast_mut::<Frame>().0 = frame;
            shell.request_redraw_at(next);
        }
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
        let bounds = layout.bounds();
        let frame = tree.state.downcast_ref::<Frame>().0;
        for index in 0..DOT_COUNT {
            let light = if self.moves { light(frame, index) } else { 0.65 };
            let dot = Quad {
                bounds: Rectangle {
                    x: bounds.x + index as f32 * (DOT + DOT_GAP),
                    y: bounds.center_y() - DOT / 2.0,
                    width: DOT,
                    height: DOT,
                },
                border: border::rounded(DOT / 2.0),
                ..Quad::default()
            };
            renderer.fill_quad(dot, self.color.scale_alpha(light));
        }
    }
}

/// The frames of a pass of the light over the words: those of a turn of the ring.
const PASS: usize = 24;
/// The words are drawn in slices this wide, each in its tone.
const SLICE: f32 = 3.0;
/// How far from its middle the light gets.
const REACH: f32 = 22.0;

/// It is only drawn: it gets no events.
struct Shimmer<'a, Message> {
    words: Element<'a, Message>,
    color: Color,
    bright: Color,
    moves: bool,
}

/// `words`, without a color of their own, in `color`: a light passes over them that turns it into
/// `bright`; none unless `moves`.
pub(crate) fn shimmer<'a, Message: 'a>(
    words: impl Into<Element<'a, Message>>,
    color: Color,
    bright: Color,
    moves: bool,
) -> Element<'a, Message> {
    Element::new(Shimmer {
        words: words.into(),
        color,
        bright,
        moves,
    })
}

/// How much light falls `x` from the start of words `width` wide in `frame`, from 0 to 1. It comes from
/// outside and leaves whole, so a pass starts as the last one ended.
fn glow(frame: usize, x: f32, width: f32) -> f32 {
    let pass = (frame % PASS) as f32 / PASS as f32;
    let middle = pass * (width + 2.0 * REACH) - REACH;
    let near = (1.0 - (x - middle).abs() / REACH).max(0.0);
    near * near * (3.0 - 2.0 * near)
}

impl<Message> Widget<Message, Theme, Renderer> for Shimmer<'_, Message> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<Frame>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(Frame::default())
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.words)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.words));
    }

    fn size(&self) -> Size<Length> {
        self.words.as_widget().size()
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let words = self.words.as_widget_mut();
        words.layout(&mut tree.children[0], renderer, limits)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        let words = self.words.as_widget_mut();
        words.operate(&mut tree.children[0], layout, renderer, operation);
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        _: mouse::Cursor,
        _: &Renderer,
        _: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        if let Event::Window(window::Event::RedrawRequested(now)) = event
            && self.moves
            && layout.bounds().intersects(viewport)
        {
            let (frame, next) = frame(*now);
            tree.state.downcast_mut::<Frame>().0 = frame;
            shell.request_redraw_at(next);
        }
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        theme: &Theme,
        _: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let mut draw = |text_color, seen: &Rectangle| {
            let style = renderer::Style { text_color };
            let words = self.words.as_widget();
            words.draw(&tree.children[0], renderer, theme, &style, layout, cursor, seen);
        };
        if !self.moves {
            return draw(self.color, viewport);
        }
        let bounds = layout.bounds();
        let frame = tree.state.downcast_ref::<Frame>().0;
        // On whole points, so that no slice shares a pixel with the next one.
        let start = bounds.x.floor();
        let slices = ((bounds.x + bounds.width - start) / SLICE).ceil() as usize;
        for slice in 0..slices {
            let x = start + slice as f32 * SLICE;
            let place = Rectangle {
                x,
                width: SLICE,
                ..bounds
            };
            if let Some(seen) = place.intersection(viewport) {
                let light = glow(frame, x + SLICE / 2.0 - bounds.x, bounds.width);
                draw(styles::mix(self.color, self.bright, light), &seen);
            }
        }
    }
}

/// The frames of a breath: 2.4 seconds.
const BREATH: usize = 30;

struct Breath {
    icon: Icon,
    size: f32,
    color: Color,
    breathes: bool,
    moves: bool,
}

#[derive(Default)]
struct Air {
    frame: usize,
    /// From -1, all out, to 1, all in; 0 at rest.
    level: f32,
}

impl Air {
    /// Goes on to `frame`, little by little also as it begins and ends; whether it needs another one.
    fn advance(&mut self, frame: usize, breathes: bool) -> bool {
        // Other things may draw several times in a frame of this one.
        if std::mem::replace(&mut self.frame, frame) != frame {
            let turn = (frame % BREATH) as f32 / BREATH as f32;
            let wanted = if breathes { (turn * TAU).sin() } else { 0.0 };
            self.level += (wanted - self.level) * 0.5;
            if !breathes && self.level.abs() < 0.02 {
                self.level = 0.0;
            }
        }
        breathes || self.level != 0.0
    }
}

/// `icon`, `size` points square, that grows and shrinks slowly while it `breathes`; still unless it
/// `moves`.
pub(crate) fn breath<'a, Message: 'a>(
    icon: Icon,
    size: f32,
    color: Color,
    breathes: bool,
    moves: bool,
) -> Element<'a, Message> {
    Element::new(Breath {
        icon,
        size,
        color,
        breathes,
        moves,
    })
}

impl<Message> Widget<Message, Theme, Renderer> for Breath {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<Air>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(Air::default())
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Fixed(self.size), Length::Fixed(self.size))
    }

    fn layout(&mut self, _: &mut Tree, _: &Renderer, limits: &layout::Limits) -> layout::Node {
        layout::atomic(limits, self.size, self.size)
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        _: mouse::Cursor,
        _: &Renderer,
        _: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        if let Event::Window(window::Event::RedrawRequested(now)) = event {
            let air = tree.state.downcast_mut::<Air>();
            let (frame, next) = frame(*now);
            if !self.moves {
                air.level = 0.0;
            } else if layout.bounds().intersects(viewport) && air.advance(frame, self.breathes) {
                shell.request_redraw_at(next);
            }
        }
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        _: &Theme,
        _: &renderer::Style,
        layout: Layout<'_>,
        _: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let level = tree.state.downcast_ref::<Air>().level;
        let bounds = layout.bounds().expand(self.size * 0.09 * level);
        let icon = Svg::new(icons::handle(self.icon)).color(self.color);
        renderer.draw_svg(icon.opacity(1.0 + 0.4 * level.min(0.0)), bounds, *viewport);
    }
}

/// The frames of what is short: 60 a second.
pub(crate) const SHORT_FRAME: Duration = Duration::from_millis(16);

/// How long a message takes to fly to its place, from the field at most this far below.
const ENTRANCE: Duration = Duration::from_millis(600);
const RISE: f32 = 320.0;
/// It is whole on the way before it gets there.
const APPEARANCE: f32 = 0.12;
/// Its size as it leaves the field.
const SMALL: f32 = 0.85;

/// The seconds passed at `now` since `start`; `None` once the entrance is over, or without one.
fn since(start: Option<Instant>, now: Instant) -> Option<f32> {
    let passed = now.saturating_duration_since(start?);
    (passed < ENTRANCE).then_some(passed.as_secs_f32())
}

/// How much of the way a spring did after `passed` seconds: it goes a bit too far and comes back.
fn spring(passed: Option<f32>) -> f32 {
    const SPEED: f32 = TAU / 0.42;
    const DAMPING: f32 = 0.78;
    let Some(passed) = passed else {
        return 1.0;
    };
    let turn = SPEED * (1.0 - DAMPING * DAMPING).sqrt();
    let (sin, cos) = (turn * passed).sin_cos();
    1.0 - (-DAMPING * SPEED * passed).exp() * (cos + DAMPING * SPEED / turn * sin)
}

/// Draws `size` times as big around `center`.
fn scaled(renderer: &mut Renderer, center: Point, size: f32, draw: impl FnOnce(&mut Renderer)) {
    let center = center - Point::ORIGIN;
    renderer.with_translation(center, |renderer| {
        renderer.with_transformation(Transformation::scale(size), |renderer| {
            renderer.with_translation(center * -1.0, draw);
        });
    });
}

/// It gets events as what is in it.
struct Entrance<'a, Message> {
    content: Element<'a, Message>,
    style: container::Style,
    start: Option<Instant>,
}

/// The seconds since it began, until it is over.
struct Passed(Option<f32>);

/// `content` on `style`, which flies from the end of what is seen to its place from `start` on; without
/// it, it is there.
pub(crate) fn entrance<'a, Message: 'a>(
    content: impl Into<Element<'a, Message>>,
    style: container::Style,
    start: Option<Instant>,
) -> Element<'a, Message> {
    Element::new(Entrance {
        content: content.into(),
        style,
        start,
    })
}

impl<Message> Widget<Message, Theme, Renderer> for Entrance<'_, Message> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<Passed>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(Passed(since(self.start, Instant::now())))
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
        let content = self.content.as_widget_mut();
        content.layout(&mut tree.children[0], renderer, limits)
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
        if let Event::Window(window::Event::RedrawRequested(now)) = event {
            let passed = since(self.start, *now);
            tree.state.downcast_mut::<Passed>().0 = passed;
            if passed.is_some() {
                shell.request_redraw_at(*now + SHORT_FRAME);
            }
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
        let passed = tree.state.downcast_ref::<Passed>().0;
        let bounds = layout.bounds();
        let there = passed.map_or(1.0, |passed| (passed / APPEARANCE).min(1.0));
        let background = self.style.background.map(|it| it.scale_alpha(there));
        let shown = container::Style {
            background,
            ..self.style
        };
        let text_color = self.style.text_color.unwrap_or(style.text_color);
        let text = renderer::Style {
            text_color: text_color.scale_alpha(there),
        };
        let draw = |renderer: &mut Renderer, seen: &Rectangle| {
            container::draw_background(renderer, &shown, bounds);
            let content = self.content.as_widget();
            content.draw(&tree.children[0], renderer, theme, &text, layout, cursor, seen);
        };
        if passed.is_none() {
            return draw(renderer, viewport);
        }
        let done = spring(passed);
        let way = (viewport.y + viewport.height - bounds.y).clamp(0.0, RISE);
        let down = Vector::new(0.0, way * (1.0 - done));
        // From the side of the button that sends it.
        let side = Point::new(bounds.x + bounds.width, bounds.center_y());
        renderer.with_translation(down, |renderer| {
            scaled(renderer, side, SMALL + (1.0 - SMALL) * done, |renderer| draw(renderer, &bounds));
        });
    }
}

/// It gets events as what is in it.
struct Pop<'a, Message> {
    content: Element<'a, Message>,
    start: Option<Instant>,
}

/// `content`, which grows in its place from `start` on, and is not seen before; without it, it is there.
pub(crate) fn pop<'a, Message: 'a>(
    content: impl Into<Element<'a, Message>>,
    start: Option<Instant>,
) -> Element<'a, Message> {
    Element::new(Pop {
        content: content.into(),
        start,
    })
}

impl<Message> Widget<Message, Theme, Renderer> for Pop<'_, Message> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<Passed>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(Passed(since(self.start, Instant::now())))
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
        let content = self.content.as_widget_mut();
        content.layout(&mut tree.children[0], renderer, limits)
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
        if let Event::Window(window::Event::RedrawRequested(now)) = event {
            let passed = Passed(since(self.start, *now));
            if passed.0.is_some() {
                shell.request_redraw_at(*now + SHORT_FRAME);
            }
            *tree.state.downcast_mut::<Passed>() = passed;
        }
        let content = self.content.as_widget_mut();
        let tree = &mut tree.children[0];
        content.update(tree, event, layout, cursor, renderer, clipboard, shell, viewport);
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
        let passed = tree.state.downcast_ref::<Passed>().0;
        let content = self.content.as_widget();
        let tree = &tree.children[0];
        if passed.is_none() {
            return content.draw(tree, renderer, theme, style, layout, cursor, viewport);
        }
        let size = spring(passed);
        if size < 0.05 {
            return;
        }
        let bounds = layout.bounds();
        // What is wide grows from its start, and an icon from its middle.
        let center = Point::new(bounds.x + bounds.width.min(bounds.height) / 2.0, bounds.center_y());
        scaled(renderer, center, size, |renderer| {
            content.draw(tree, renderer, theme, style, layout, cursor, &bounds);
        });
    }
}

/// How long the background takes to melt into the next one.
const MELT: Duration = Duration::from_millis(450);

/// `done` of something that starts and ends slowly.
fn eased(done: f32) -> f32 {
    done * done * (3.0 - 2.0 * done)
}

/// Fast at first and slow at the end, for what answers a click.
pub(crate) fn eased_out(done: f32) -> f32 {
    1.0 - (1.0 - done).powi(4)
}

struct Backdrop {
    image: Option<Handle>,
    /// Another one is being made: what is there stays.
    awaited: bool,
    moves: bool,
}

/// What a [`Backdrop`] draws.
#[derive(Default)]
struct Melt {
    before: Option<Handle>,
    shown: Option<Handle>,
    /// `shown` is new: it starts with the next frame.
    begins: bool,
    start: Option<Instant>,
    done: f32,
}

impl Melt {
    fn follow(&mut self, backdrop: &Backdrop) {
        if self.shown == backdrop.image || (backdrop.image.is_none() && backdrop.awaited) {
            return;
        }
        // One that had hardly begun to show gives its place away.
        let before = std::mem::replace(&mut self.shown, backdrop.image.clone());
        if self.done > 0.5 {
            self.before = before;
        }
        self.begins = backdrop.moves;
        self.start = None;
        self.done = if backdrop.moves { 0.0 } else { 1.0 };
        if !backdrop.moves {
            self.before = None;
        }
    }

    /// Goes on to `now`; whether it needs another frame.
    fn advance(&mut self, now: Instant) -> bool {
        if std::mem::take(&mut self.begins) {
            self.start = Some(now);
        }
        let Some(start) = self.start else {
            return false;
        };
        let passed = now.saturating_duration_since(start).as_secs_f32() / MELT.as_secs_f32();
        self.done = passed.min(1.0);
        if self.done == 1.0 {
            self.start = None;
            self.before = None;
        }
        self.start.is_some()
    }
}

/// `image` filling its box; a new one appears over the one before. While it is `awaited`, the one before
/// stays.
pub(crate) fn backdrop<'a, Message: 'a>(
    image: Option<Handle>,
    awaited: bool,
    moves: bool,
) -> Element<'a, Message> {
    Element::new(Backdrop {
        image,
        awaited,
        moves,
    })
}

impl<Message> Widget<Message, Theme, Renderer> for Backdrop {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<Melt>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(Melt {
            shown: self.image.clone(),
            done: 1.0,
            ..Melt::default()
        })
    }

    fn diff(&self, tree: &mut Tree) {
        tree.state.downcast_mut::<Melt>().follow(self);
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Fill)
    }

    fn layout(&mut self, _: &mut Tree, _: &Renderer, limits: &layout::Limits) -> layout::Node {
        layout::atomic(limits, Length::Fill, Length::Fill)
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        _: Layout<'_>,
        _: mouse::Cursor,
        _: &Renderer,
        _: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        _: &Rectangle,
    ) {
        if let Event::Window(window::Event::RedrawRequested(now)) = event
            && tree.state.downcast_mut::<Melt>().advance(*now)
        {
            shell.request_redraw_at(*now + SHORT_FRAME);
        }
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        _: &Theme,
        _: &renderer::Style,
        layout: Layout<'_>,
        _: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let melt = tree.state.downcast_ref::<Melt>();
        let bounds = layout.bounds();
        let Some(seen) = bounds.intersection(viewport) else {
            return;
        };
        let done = eased(melt.done);
        if let Some(before) = &melt.before {
            // Under another one it is whole, or what is behind both would show through.
            let opacity = if melt.shown.is_some() { 1.0 } else { 1.0 - done };
            renderer.draw_image(Image::new(before).opacity(opacity), bounds, seen);
        }
        if let Some(shown) = &melt.shown {
            let shown = Image::new(shown).opacity(done);
            // In a layer of its own it is surely over the one before.
            renderer.with_layer(seen, |renderer| renderer.draw_image(shown, bounds, seen));
        }
    }
}

/// How long the message field takes from the middle of a new thread to the end of its chat.
const GLIDE: Duration = Duration::from_millis(380);

/// Where something ends on screen, as last drawn.
pub(crate) type Place = Rc<Cell<Option<f32>>>;

/// What a [`Glide`] does.
pub(crate) enum Way {
    /// It is there: it says so.
    From(Place),
    /// It comes from there since then; `None`: it is where it goes.
    To(Place, Option<Instant>),
    /// What is scrolled, as a message is sent then: it goes up with it instead of jumping.
    Scroll(Option<Instant>),
    /// One of a list: when its order changes it goes from where it was.
    Order(Order),
    /// The list itself, a column with these keys: what it has keep their states in another order.
    List(Vec<u64>),
}

/// Where the things of a list are, by their keys.
pub(crate) type Spots = Rc<RefCell<HashMap<u64, Spot>>>;

#[derive(Debug, Clone, Copy)]
pub(crate) struct Spot {
    order: usize,
    /// Where it is laid out.
    y: f32,
    /// How far from there it was when its order changed, and when that was.
    away: f32,
    start: Option<Instant>,
}

pub(crate) struct Order {
    pub(crate) spots: Spots,
    /// Its own first; the others are folded in it, and come out of it.
    pub(crate) keys: Vec<u64>,
    pub(crate) order: usize,
    pub(crate) moves: bool,
}

impl Order {
    /// How far below `y`, where it is laid out, it is at `now`.
    fn below(&self, y: f32, now: Instant) -> f32 {
        let mut spots = self.spots.borrow_mut();
        let mut below = 0.0;
        for (index, key) in self.keys.iter().enumerate() {
            let new = Spot {
                order: self.order,
                y,
                away: 0.0,
                start: None,
            };
            let spot = spots.entry(*key).or_insert(new);
            let remains = |spot: &Spot| spot.start.map_or(0.0, |start| spot.away * left(start, now));
            if spot.order != self.order {
                spot.away = spot.y + remains(spot) - y;
                spot.start = (self.moves && index == 0).then_some(now);
                spot.order = self.order;
            }
            spot.y = y;
            if index == 0 {
                below = if self.moves { remains(spot) } else { 0.0 };
                if below == 0.0 {
                    spot.start = None;
                }
            }
        }
        below
    }
}

struct Glide<'a, Message> {
    content: Element<'a, Message>,
    way: Way,
}

/// The scroll that a message sent causes comes within this many seconds.
const JUMP: f32 = 0.15;

#[derive(Default)]
struct Above {
    /// How far above its place it is.
    now: f32,
    /// How far it was scrolled in the last frame, and how much of that was a jump.
    scrolled: Option<f32>,
    jump: f32,
    /// Those of a list.
    keys: Vec<u64>,
}

impl Above {
    /// Of what is `scrolled` so far, of which `seen` is on screen, `passed` seconds after a message.
    fn scroll(&mut self, scrolled: f32, seen: f32, passed: Option<f32>) {
        let before = self.scrolled.replace(scrolled).unwrap_or(scrolled);
        match passed {
            Some(passed) if passed < JUMP => {
                self.jump = (self.jump + (scrolled - before).max(0.0)).min(seen);
            }
            Some(_) => {}
            None => self.jump = 0.0,
        }
        self.now = -self.jump * (1.0 - spring(passed));
    }
}

/// `content` on its `way`, where it works as ever.
pub(crate) fn glide<'a, Message: 'a>(
    content: impl Into<Element<'a, Message>>,
    way: Way,
) -> Element<'a, Message> {
    Element::new(Glide {
        content: content.into(),
        way,
    })
}

/// How much is left at `now` of a way that began at `start`.
fn left(start: Instant, now: Instant) -> f32 {
    let passed = now.saturating_duration_since(start).as_secs_f32() / GLIDE.as_secs_f32();
    1.0 - eased(passed.min(1.0))
}

impl<Message> Widget<Message, Theme, Renderer> for Glide<'_, Message> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<Above>()
    }

    fn state(&self) -> tree::State {
        let keys = match &self.way {
            Way::List(keys) => keys.clone(),
            _ => Vec::new(),
        };
        tree::State::new(Above {
            keys,
            ..Above::default()
        })
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }

    fn diff(&self, tree: &mut Tree) {
        if let Way::List(keys) = &self.way {
            let above = tree.state.downcast_mut::<Above>();
            if above.keys != *keys {
                // iced's keyed column takes states of other widgets for its own when it changes.
                let before = std::mem::replace(&mut above.keys, keys.clone());
                let list = &mut tree.children[0].children;
                let mut states: HashMap<_, _> = before.into_iter().zip(list.drain(..)).collect();
                let state = |key| states.remove(key).unwrap_or_else(Tree::empty);
                list.extend(keys.iter().map(state));
            }
        }
        tree.diff_children(std::slice::from_ref(&self.content));
    }

    fn size(&self) -> Size<Length> {
        self.content.as_widget().size()
    }

    fn size_hint(&self) -> Size<Length> {
        self.content.as_widget().size_hint()
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let content = self.content.as_widget_mut();
        content.layout(&mut tree.children[0], renderer, limits)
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
        if let Event::Window(window::Event::RedrawRequested(now)) = event {
            let bounds = layout.bounds();
            let end = bounds.y + bounds.height;
            let above = tree.state.downcast_mut::<Above>();
            let mut goes_on = false;
            match &self.way {
                Way::From(place) => place.set(Some(end)),
                Way::To(place, start) => {
                    let left = start.map_or(0.0, |start| left(start, *now));
                    above.now = place.get().map_or(0.0, |place| (end - place) * left);
                    goes_on = above.now != 0.0;
                }
                Way::Scroll(start) => {
                    let passed = since(*start, *now);
                    above.scroll(viewport.y - bounds.y, viewport.height, passed);
                    goes_on = passed.is_some();
                }
                Way::List(_) => {}
                Way::Order(order) => {
                    above.now = -order.below(bounds.y, *now);
                    goes_on = above.now != 0.0;
                }
            }
            if goes_on {
                shell.request_redraw_at(*now + SHORT_FRAME);
            }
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
        let above = tree.state.downcast_ref::<Above>().now;
        let content = self.content.as_widget();
        let tree = &tree.children[0];
        if above == 0.0 {
            return content.draw(tree, renderer, theme, style, layout, cursor, viewport);
        }
        let up = Vector::new(0.0, -above);
        renderer.with_translation(up, |renderer| {
            content.draw(tree, renderer, theme, style, layout, cursor, &(*viewport - up));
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
        let content = self.content.as_widget_mut();
        content.overlay(&mut tree.children[0], layout, renderer, viewport, translation)
    }
}

/// A column of `lines`, each with its key.
pub(crate) fn list<'a, Message: 'a>(lines: Vec<(u64, Element<'a, Message>)>) -> Element<'a, Message> {
    let (keys, lines): (Vec<_>, Vec<_>) = lines.into_iter().unzip();
    glide(iced::widget::column(lines).spacing(2), Way::List(keys))
}

/// How long something takes to unfold or to fold.
const FOLD: Duration = Duration::from_millis(240);
/// The most that is seen of it on its way.
const TALL: f32 = 1_600.0;

/// The size of what is tucked away as it is gone.
const TUCKED: f32 = 0.9;

struct Unfold<'a, Message> {
    content: Element<'a, Message>,
    open: bool,
    moves: bool,
    /// Since when it goes under what is below it, which is on its way too ([`GLIDE`]).
    leaves: Option<Instant>,
}

/// How much of it is out.
struct Out {
    open: bool,
    /// From 0 to 1, now and as it began to change.
    now: f32,
    from: f32,
    begins: bool,
    start: Option<Instant>,
    leaves: Option<Instant>,
}

impl Out {
    /// It was whole until `since`.
    fn leave(&mut self, since: Instant) {
        if self.leaves != Some(since) {
            let gone = since.elapsed() >= GLIDE;
            let now = f32::from(u8::from(!gone));
            let start = (!gone).then_some(since);
            *self = Self { open: false, now, from: now, begins: false, start, leaves: Some(since) };
        }
    }

    fn turn(&mut self, open: bool, moves: bool) {
        if self.open != open {
            self.open = open;
            self.from = self.now;
            self.start = None;
            self.begins = moves;
        }
        if !moves {
            // Also what was on its way.
            self.now = f32::from(u8::from(open));
            self.start = None;
            self.begins = false;
        }
    }

    /// Goes on to `now`; whether it changed.
    fn advance(&mut self, now: Instant) -> bool {
        if std::mem::take(&mut self.begins) {
            self.start = Some(now);
        }
        let Some(start) = self.start else {
            return false;
        };
        let takes = if self.leaves.is_some() { GLIDE } else { FOLD };
        let passed = now.saturating_duration_since(start).as_secs_f32() / takes.as_secs_f32();
        let end = f32::from(u8::from(self.open));
        self.now = self.from + (end - self.from) * eased(passed.min(1.0));
        if passed >= 1.0 {
            self.now = end;
            self.start = None;
        }
        true
    }
}

/// `content` under a heading: it unfolds as it becomes `open`, and folds when it is not any more. Folded,
/// it is not there.
pub(crate) fn unfold<'a, Message: 'a>(
    content: impl Into<Element<'a, Message>>,
    open: bool,
    moves: bool,
) -> Element<'a, Message> {
    Element::new(Unfold {
        content: content.into(),
        open,
        moves,
        leaves: None,
    })
}

/// `content` that is not there any more: from `since` on it goes under what is below it. `None`: it is
/// gone.
pub(crate) fn tuck<'a, Message: 'a>(
    content: impl Into<Element<'a, Message>>,
    since: Option<Instant>,
) -> Element<'a, Message> {
    Element::new(Unfold {
        content: content.into(),
        open: false,
        moves: since.is_some(),
        leaves: since,
    })
}

impl<Message> Widget<Message, Theme, Renderer> for Unfold<'_, Message> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<Out>()
    }

    fn state(&self) -> tree::State {
        let now = f32::from(u8::from(self.open));
        let mut out = Out {
            open: self.open,
            now,
            from: now,
            begins: false,
            start: None,
            leaves: None,
        };
        if let Some(since) = self.leaves {
            out.leave(since);
        }
        tree::State::new(out)
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }

    fn diff(&self, tree: &mut Tree) {
        let out = tree.state.downcast_mut::<Out>();
        match self.leaves {
            Some(since) => out.leave(since),
            None => out.turn(self.open, self.moves),
        }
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
        let out = tree.state.downcast_ref::<Out>();
        if out.now == 0.0 && !out.begins && out.start.is_none() {
            return layout::Node::new(Size::ZERO);
        }
        let out = out.now;
        let content = self.content.as_widget_mut();
        let content = content.layout(&mut tree.children[0], renderer, limits);
        let size = content.size();
        // What is taller than a window would seem to do nothing, and then come or go at once.
        let height = if out < 1.0 { size.height.min(TALL) * out } else { size.height };
        layout::Node::with_children(Size::new(size.width, height), vec![content])
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        if let Some(inside) = layout.children().next().filter(|_| self.open) {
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
            && tree.state.downcast_mut::<Out>().advance(*now)
        {
            shell.invalidate_layout();
            shell.request_redraw_at(*now + SHORT_FRAME);
        }
        let inside = layout.children().next().filter(|_| self.open);
        let seen = layout.bounds().intersection(viewport);
        if let (Some(inside), Some(seen)) = (inside, seen) {
            let content = self.content.as_widget_mut();
            let tree = &mut tree.children[0];
            content.update(tree, event, inside, cursor, renderer, clipboard, shell, &seen);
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
        let inside = layout.children().next().filter(|_| cursor.is_over(layout.bounds()));
        inside.map_or_else(mouse::Interaction::default, |inside| {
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
        let inside = layout.children().next();
        let (Some(inside), Some(seen)) = (inside, layout.bounds().intersection(viewport)) else {
            return;
        };
        let now = tree.state.downcast_ref::<Out>().now;
        let whole = now == 1.0;
        let content = self.content.as_widget();
        let tree = &tree.children[0];
        if whole {
            return content.draw(tree, renderer, theme, style, inside, cursor, viewport);
        }
        renderer.with_layer(seen, |renderer| {
            if self.leaves.is_none() {
                return content.draw(tree, renderer, theme, style, inside, cursor, &seen);
            }
            // Smaller and smaller around the middle of its end.
            let size = TUCKED + (1.0 - TUCKED) * now;
            let bounds = layout.bounds();
            let middle = Vector::new(bounds.center_x(), bounds.y + bounds.height);
            let smaller = Transformation::translate(middle.x, middle.y)
                * Transformation::scale(size)
                * Transformation::translate(-middle.x, -middle.y);
            renderer.with_transformation(smaller, |renderer| {
                content.draw(tree, renderer, theme, style, inside, cursor, &inside.bounds());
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
        let inside = layout.children().next().filter(|_| self.open)?;
        let content = self.content.as_widget_mut();
        content.overlay(&mut tree.children[0], inside, renderer, viewport, translation)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_dots_light_up_one_after_the_other() {
        let brightest = |index| {
            let lights = (0..WAVE).map(|frame| light(frame, index));
            let brightest = lights.enumerate().max_by(|a, b| a.1.total_cmp(&b.1));
            brightest.unwrap().0
        };
        assert!(brightest(0) < brightest(1) && brightest(1) < brightest(2));
        assert!((0..WAVE).all(|frame| (0.29..=1.0).contains(&light(frame, 0))));
    }

    #[test]
    fn the_light_passes_over_the_words_from_start_to_end() {
        let brightest = |x| {
            let lights = (0..PASS).map(|frame| glow(frame, x, 60.0));
            let brightest = lights.enumerate().max_by(|a, b| a.1.total_cmp(&b.1));
            brightest.unwrap()
        };
        let [start, middle, end] = [2.0, 30.0, 58.0].map(brightest);
        assert!(start.0 < middle.0 && middle.0 < end.0);
        assert!([start, middle, end].iter().all(|(_, light)| *light > 0.8));
        assert_eq!(glow(0, 1.0, 60.0), glow(PASS, 1.0, 60.0));
        assert!((0..=60).all(|x| glow(0, x as f32, 60.0) < 0.1));
    }

    #[test]
    fn a_background_stays_until_the_next_one_is_made_and_melts_into_it() {
        let [first, second] = [1, 2].map(|it| Handle::from_rgba(1, 1, vec![it; 4]));
        let wants = |image: Option<&Handle>, awaited, moves| Backdrop {
            image: image.cloned(),
            awaited,
            moves,
        };
        let mut melt = Melt {
            shown: Some(first.clone()),
            done: 1.0,
            ..Melt::default()
        };
        let now = Instant::now();
        melt.follow(&wants(None, true, true));
        assert_eq!(melt.shown.as_ref(), Some(&first), "the next one is not made yet");
        assert!(!melt.advance(now));

        melt.follow(&wants(Some(&second), false, true));
        assert!(melt.advance(now));
        assert_eq!((melt.before.as_ref(), melt.done), (Some(&first), 0.0));
        assert!(melt.advance(now + MELT / 2));
        assert!(!melt.advance(now + MELT));
        assert_eq!((melt.before.as_ref(), melt.done), (None, 1.0));
        assert_eq!(melt.shown.as_ref(), Some(&second));

        // With less motion, at once.
        melt.follow(&wants(Some(&first), false, false));
        assert_eq!((melt.before.as_ref(), melt.done), (None, 1.0));
        assert!(!melt.advance(now + MELT));
    }

    #[test]
    fn an_entrance_goes_a_bit_too_far_comes_back_and_ends() {
        let start = Instant::now();
        assert_eq!(since(None, start), None);
        assert_eq!(since(Some(start), start + ENTRANCE), None);
        assert_eq!(spring(since(Some(start), start)), 0.0);
        let way: Vec<f32> = (0..60).map(|step| spring(Some(step as f32 / 100.0))).collect();
        let farthest = way.iter().copied().fold(0.0, f32::max);
        assert!(farthest > 1.005 && farthest < 1.04, "{farthest}");
        assert!((way[59] - 1.0).abs() < 0.002, "it does not jump at the end");
        assert_eq!(spring(None), 1.0);
    }

    #[test]
    fn a_breath_goes_in_and_out_and_ends_at_rest() {
        let mut air = Air::default();
        assert!(!air.advance(1, false), "at rest there are no frames");
        let mut levels = Vec::new();
        for frame in 2..2 + 2 * BREATH {
            assert!(air.advance(frame, true));
            levels.push(air.level);
        }
        assert!(levels.iter().any(|it| *it > 0.8) && levels.iter().any(|it| *it < -0.8));
        assert!(levels.windows(2).all(|two| (two[0] - two[1]).abs() < 0.25), "no jumps");
        let ends = (100..110).any(|frame| !air.advance(frame, false));
        assert!(ends && air.level == 0.0);
    }

    #[test]
    fn one_of_a_list_goes_from_where_it_was_only_if_its_order_changes() {
        let spots = Spots::default();
        let one = |keys: &[u64], order| Order {
            spots: spots.clone(),
            keys: keys.to_vec(),
            order,
            moves: true,
        };
        let now = Instant::now();
        assert_eq!(one(&[1], 0).below(10.0, now), 0.0);
        // Something above it unfolded.
        assert_eq!(one(&[1], 0).below(50.0, now), 0.0);
        assert_eq!(one(&[1], 1).below(90.0, now), -40.0);
        assert_eq!(one(&[1], 1).below(90.0, now + GLIDE), 0.0);
        // It was folded in another one.
        assert_eq!(one(&[7, 2], 9).below(200.0, now), 0.0);
        assert_eq!(one(&[2], 0).below(10.0, now), 190.0);
    }

    #[test]
    fn what_folds_goes_on_from_where_it_is() {
        let mut out = Out { open: true, now: 1.0, from: 1.0, begins: false, start: None, leaves: None };
        let now = Instant::now();
        assert!(!out.advance(now));
        out.turn(false, true);
        assert!(out.advance(now) && out.advance(now + FOLD / 2));
        assert_eq!(out.now, 0.5);
        out.turn(true, true);
        out.advance(now);
        assert_eq!(out.now, 0.5);
        out.advance(now + FOLD);
        assert!(out.now == 1.0 && !out.advance(now + FOLD));
        out.turn(false, false);
        assert!(out.now == 0.0 && !out.advance(now));
    }

    #[test]
    fn what_a_message_scrolls_goes_there_little_by_little() {
        let mut above = Above::default();
        above.scroll(100.0, 500.0, None);
        assert_eq!(above.now, 0.0);
        // The message is there and the scroll comes a frame later.
        above.scroll(100.0, 500.0, Some(0.0));
        above.scroll(180.0, 500.0, Some(0.016));
        assert!(above.now < -70.0 && above.now > -80.0, "{}", above.now);
        above.scroll(180.0, 500.0, Some(0.2));
        assert!(above.now > -20.0, "{}", above.now);
        above.scroll(180.0, 500.0, None);
        assert_eq!(above.now, 0.0);
        // The wheel is not a message.
        above.scroll(400.0, 500.0, None);
        assert_eq!(above.now, 0.0);
    }
}
