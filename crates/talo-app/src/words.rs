//! The words of a reply as they arrive: each one goes from blurred to sharp, one after the other from
//! left to right. A [`Wave`] knows when each word of a text arrived; [`arriving`] draws the ones on
//! their way and leaves the rest to the text itself. As the rest of what moves, it asks for its own next
//! frame and the app is not built again; once the last word is there, there are no frames.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::f32::consts::TAU;
use std::rc::Rc;
use std::time::{Duration, Instant};

use iced::advanced::renderer::Quad;
use iced::advanced::text::{self, Paragraph as _, Renderer as _};
use iced::advanced::widget::{Operation, Tree, tree};
use iced::advanced::{Clipboard, Layout, Renderer as _, Shell, Widget, layout, mouse, overlay, renderer};
use iced::widget::markdown;
use iced::widget::text::{LineHeight, Span};
use iced::{
    Background, Color, Element, Event, Font, Pixels, Point, Rectangle, Renderer, Size, Theme, Vector,
    alignment, window,
};

use crate::motion::{SHORT_FRAME, eased_out};

/// How long a word takes to be sharp.
const ARRIVAL: Duration = Duration::from_millis(800);
/// From one word to the next.
const STEP: Duration = Duration::from_millis(45);
/// With more words waiting than those that start in this time, the wave goes faster.
const LAG: Duration = Duration::from_millis(1200);
/// From one word to the next at the fastest: an agent may tell a long text in one go, and it must not
/// appear at once.
const FASTEST: Duration = Duration::from_millis(12);
/// Words that arrive this close are drawn as one.
const TOGETHER: Duration = Duration::from_millis(30);
/// How far the blur of a word reaches as it starts.
const BLUR: f32 = 4.0;
/// iced cannot blur a text: this many faint copies around its place look like it.
const COPIES: usize = 20;

/// Over and under a line, for the background of inline code.
const MARGIN: f32 = 2.0;

type Spans = [Span<'static, markdown::Uri>];

/// When the words of a text arrived.
#[derive(Debug, Default)]
pub(crate) struct Wave {
    /// The words known; `None` until it is seen for the first time, if what it has then is not new.
    total: Option<usize>,
    /// When each of the last ones starts, in order; those before them are there.
    starts: VecDeque<Instant>,
    /// How much of the height of the text is taken while it grows; `None`: all of it.
    taken: Option<f32>,
    /// The height it had when it was last laid out.
    height: f32,
    /// The end of the last line or block that began, in the window.
    reach: f32,
}

impl Wave {
    /// Of a text that begins now: all its words are new.
    fn new() -> Self {
        Self { total: Some(0), ..Self::default() }
    }

    /// The text has `total` words at `now`; the new ones come one after the other, or are there at once
    /// unless it `moves`.
    fn grow(&mut self, total: usize, now: Instant, moves: bool) {
        let known = self.total.replace(total).unwrap_or(total);
        while self.starts.front().is_some_and(|start| *start + ARRIVAL <= now) {
            self.starts.pop_front();
        }
        if !moves {
            self.taken = None;
            return self.starts.clear();
        }
        // What was written changed, as when a mark closes: the words that go are the last ones.
        self.starts.truncate(self.starts.len().saturating_sub(known.saturating_sub(total)));
        let new = total.saturating_sub(known);
        if new == 0 {
            return;
        }
        // Those that wait take the new pace too.
        let began = self.starts.partition_point(|start| *start <= now);
        let waiting = (self.starts.len() - began + new) as u32;
        self.starts.truncate(began);
        let step = (LAG / waiting).clamp(FASTEST, STEP);
        let from = self.starts.back().map_or(now, |last| (*last + step).max(now));
        self.taken = self.taken.or(Some(self.height));
        self.starts.extend((0..waiting).map(|word| from + step * word));
    }

    /// How many words are there for sure, without looking at the time.
    fn settled(&self) -> usize {
        self.total.unwrap_or(usize::MAX).saturating_sub(self.starts.len())
    }

    /// When word `index` starts; `None` if it is there.
    fn start(&self, index: usize) -> Option<Instant> {
        self.starts.get(index.checked_sub(self.settled())?).copied()
    }

    /// Something of the text that ends at `end` in the window began.
    fn reaches(&mut self, end: f32) {
        self.reach = self.reach.max(end);
    }

    /// When a block whose first word is `first` starts. One at the end without words yet, as a list
    /// whose mark was just written, comes after the last word.
    fn block_start(&self, first: usize) -> Option<Instant> {
        if self.total.is_some_and(|total| first >= total) {
            return self.starts.back().map(|last| *last + STEP);
        }
        self.start(first)
    }
}

/// The waves of the last reply of a thread, by the place of each text in its turn.
#[derive(Debug, Clone, Default)]
pub(crate) struct Waves {
    /// The `sequence` of the reply.
    reply: Cell<Option<i64>>,
    /// It was on screen: a text that appears now is new.
    seen: Cell<bool>,
    texts: RefCell<HashMap<usize, Rc<RefCell<Wave>>>>,
}

impl Waves {
    /// Reply `reply` begins, empty.
    pub(crate) fn begin(&self, reply: i64) {
        self.follow(Some(reply), true);
    }

    /// The thread is opened: what it has is there already.
    pub(crate) fn settle(&self) {
        self.follow(None, false);
    }

    fn follow(&self, reply: Option<i64>, seen: bool) {
        self.reply.set(reply);
        self.seen.set(seen);
        self.texts.borrow_mut().clear();
    }

    /// The wave of text `item` of reply `reply`; none if nothing of it is new.
    pub(crate) fn of(&self, reply: i64, item: usize, streams: bool) -> Option<Rc<RefCell<Wave>>> {
        if self.reply.get() != Some(reply) {
            if !streams {
                return None;
            }
            self.follow(Some(reply), false);
        }
        let mut texts = self.texts.borrow_mut();
        if !streams {
            return texts.get(&item).cloned();
        }
        let wave = || if self.seen.get() { Wave::new() } else { Wave::default() };
        Some(texts.entry(item).or_insert_with(|| Rc::new(RefCell::new(wave()))).clone())
    }

    /// Reply `reply` is on screen.
    pub(crate) fn see(&self, reply: i64) {
        if self.reply.get() == Some(reply) {
            self.seen.set(true);
        }
    }
}

/// Counts the words of a text as its blocks are built, in order.
pub(crate) struct Count {
    wave: Option<Rc<RefCell<Wave>>>,
    words: Cell<usize>,
}

impl Count {
    pub(crate) fn new(wave: Option<Rc<RefCell<Wave>>>) -> Self {
        Self { wave, words: Cell::new(0) }
    }

    /// `content`, the text of `spans`, with its new words on their way. `whole`: it comes as one word, as
    /// a line of code does.
    pub(crate) fn arriving<'a, Message: 'a>(
        &self,
        content: impl Into<Element<'a, Message>>,
        spans: &Spans,
        look: Look,
        whole: bool,
    ) -> Element<'a, Message> {
        let content = content.into();
        let Some(wave) = &self.wave else {
            return content;
        };
        let first = self.words.get();
        let words = if whole { 1 } else { spans.iter().map(|span| words(span).count()).sum() };
        self.words.set(first + words);
        if first + words <= wave.borrow().settled() {
            return content;
        }
        Element::new(Arriving {
            content,
            pieces: pieces(spans, whole),
            look,
            first,
            wave: wave.clone(),
        })
    }

    /// The block that `build` makes, which has more than text (a list, a card of code): it comes down
    /// with its first word, and not empty before it.
    pub(crate) fn block<'a, Message: 'a>(
        &self,
        build: impl FnOnce() -> Element<'a, Message>,
    ) -> Element<'a, Message> {
        let first = self.words.get();
        let content = build();
        match &self.wave {
            Some(wave) if first >= wave.borrow().settled() => {
                let words = self.words.get() - first;
                Element::new(Unrolling { content, first, words, wave: wave.clone() })
            }
            _ => content,
        }
    }

    /// Every block is built.
    pub(crate) fn end(&self, moves: bool) {
        if let Some(wave) = &self.wave {
            wave.borrow_mut().grow(self.words.get(), Instant::now(), moves);
        }
    }

    /// The whole text, which takes its place as its words arrive. After [`Count::end`].
    pub(crate) fn growing<'a, Message: 'a>(
        &self,
        content: impl Into<Element<'a, Message>>,
    ) -> Element<'a, Message> {
        let content = content.into();
        match &self.wave {
            Some(wave) => Element::new(Growing { content, wave: wave.clone() }),
            None => content,
        }
    }
}

/// How the text of an [`Arriving`] is laid out: as its content.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Look {
    pub(crate) size: Pixels,
    pub(crate) line_height: LineHeight,
    pub(crate) font: Option<Font>,
}

/// The words of a span, each with the space after it. One with a background is a single word.
fn words<'a>(span: &'a Span<'static, markdown::Uri>) -> impl Iterator<Item = &'a str> {
    let whole = span.highlight.is_some();
    let mut rest: &str = &span.text;
    std::iter::from_fn(move || {
        if rest.is_empty() {
            return None;
        }
        let space = rest.find(char::is_whitespace).filter(|_| !whole);
        let end = space.and_then(|space| {
            rest[space..].find(|letter: char| !letter.is_whitespace()).map(|after| space + after)
        });
        let (word, after) = rest.split_at(end.unwrap_or(rest.len()));
        rest = after;
        Some(word)
    })
}

/// A word, or a part of one, to draw on its own.
struct Piece {
    /// Without a color, so it takes the one it is drawn with.
    span: Span<'static, ()>,
    color: Option<Color>,
    word: usize,
}

fn pieces(spans: &Spans, whole: bool) -> Vec<Piece> {
    let mut pieces = Vec::new();
    for span in spans {
        for word in words(span) {
            pieces.push(Piece {
                span: Span {
                    text: word.to_owned().into(),
                    size: span.size,
                    line_height: span.line_height,
                    font: span.font,
                    highlight: span.highlight,
                    padding: span.padding,
                    ..Span::default()
                },
                color: span.color,
                word: if whole { 0 } else { pieces.len() },
            });
        }
    }
    pieces
}

struct Arriving<'a, Message> {
    content: Element<'a, Message>,
    pieces: Vec<Piece>,
    look: Look,
    /// The place of its first word in the text.
    first: usize,
    wave: Rc<RefCell<Wave>>,
}

#[derive(Default)]
struct State {
    spans: Vec<Span<'static, ()>>,
    paragraph: <Renderer as text::Renderer>::Paragraph,
    width: f32,
    now: Option<Instant>,
}

impl<Message> Arriving<'_, Message> {
    fn start(&self, piece: &Piece) -> Option<Instant> {
        self.wave.borrow().start(self.first + piece.word)
    }

    /// Whether a word of it is not sharp yet at `now`.
    fn goes_on(&self, now: Instant) -> bool {
        let last = self.pieces.last().and_then(|piece| self.start(piece));
        last.is_some_and(|start| now < start + ARRIVAL)
    }
}

impl<Message> Widget<Message, Theme, Renderer> for Arriving<'_, Message> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::default())
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.content));
    }

    fn size(&self) -> Size<iced::Length> {
        self.content.as_widget().size()
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let state = tree.state.downcast_mut::<State>();
        let bounds = limits.max();
        let same = state.spans.len() == self.pieces.len()
            && state.spans.iter().zip(&self.pieces).all(|(span, piece)| *span == piece.span);
        if !same || state.width != bounds.width {
            state.spans = self.pieces.iter().map(|piece| piece.span.clone()).collect();
            state.width = bounds.width;
            state.paragraph = text::Paragraph::with_spans(text::Text {
                content: state.spans.as_slice(),
                bounds,
                size: self.look.size,
                line_height: self.look.line_height,
                font: self.look.font.unwrap_or_else(|| renderer.default_font()),
                align_x: text::Alignment::Default,
                align_y: alignment::Vertical::Top,
                shaping: text::Shaping::Advanced,
                wrapping: text::Wrapping::default(),
            });
        }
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
            let state = tree.state.downcast_mut::<State>();
            state.now = Some(*now);
            let began = |piece: &Piece| self.start(piece).is_none_or(|start| start <= *now);
            let lines = self.pieces.iter().rposition(began).map(|last| state.paragraph.span_bounds(last));
            if let Some(line) = lines.as_ref().and_then(|lines| lines.last()) {
                self.wave.borrow_mut().reaches(layout.bounds().y + line.y + line.height);
            }
            if self.goes_on(*now) && layout.bounds().intersects(viewport) {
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
        let bounds = layout.bounds();
        if !bounds.intersects(viewport) {
            return;
        }
        let state = tree.state.downcast_ref::<State>();
        let draw = |renderer: &mut Renderer, seen: &Rectangle| {
            let content = self.content.as_widget();
            content.draw(&tree.children[0], renderer, theme, style, layout, cursor, seen);
        };
        let Some(now) = state.now.filter(|now| self.goes_on(*now)) else {
            return draw(renderer, viewport);
        };
        let origin = bounds.position() - Point::ORIGIN;
        let on_the_way = |piece: &Piece| self.start(piece).is_some_and(|start| now < start + ARRIVAL);
        let there = self.pieces.iter().take_while(|piece| !on_the_way(piece)).count();

        // Those on their way, in groups that look the same.
        let mut groups: Vec<Group> = Vec::new();
        let mut edge: Option<Rectangle> = None;
        let mut code_comes = false;
        for (index, piece) in self.pieces.iter().enumerate().skip(there) {
            let places = state.paragraph.span_bounds(index);
            if edge.is_none() {
                edge = places.first().map(|place| *place + origin);
            }
            code_comes |= piece.span.highlight.is_some()
                && edge.is_some_and(|edge| places.iter().any(|place| (*place + origin).y == edge.y));
            let Some(start) = self.start(piece).filter(|start| *start <= now) else {
                continue;
            };
            let color = piece.color.unwrap_or(style.text_color);
            for place in places {
                let place = place + origin;
                let last = groups.last_mut().filter(|last| last.joins(place, start, color, piece));
                match last {
                    Some(last) => last.place.width = place.x + place.width - last.place.x,
                    None => groups.push(Group { place, start, color, span: piece.span.clone() }),
                }
            }
        }

        // The words that are there: the lines above, and the start of the line of the first one that is not.
        if let Some(edge) = edge.filter(|_| there > 0) {
            // The background of inline code goes a bit out of its place: that of the lines above goes over
            // this one, unless it would show some of one on its way.
            let out = self.pieces[there - 1].span.padding.right;
            let top = if code_comes { edge.y - MARGIN } else { edge.y + MARGIN };
            let bottom = edge.y + edge.height + MARGIN;
            let above = Rectangle { y: bounds.y - MARGIN, height: top - bounds.y + MARGIN, ..*viewport };
            let left =
                Rectangle { y: top, height: bottom - top, width: edge.x + out - viewport.x, ..*viewport };
            for part in [above, left] {
                if let Some(seen) = part.intersection(viewport) {
                    renderer.with_layer(seen, |renderer| draw(renderer, &seen));
                }
            }
        }
        for group in groups {
            let done = now.saturating_duration_since(group.start).as_secs_f32() / ARRIVAL.as_secs_f32();
            group.draw(renderer, &state.paragraph, origin, eased_out(done.min(1.0)), viewport);
        }
    }
}

/// How long a block takes to come down.
const UNROLL: Duration = Duration::from_millis(500);

struct Unrolling<'a, Message> {
    content: Element<'a, Message>,
    /// The place of its first word in the text, and how many it has.
    first: usize,
    words: usize,
    wave: Rc<RefCell<Wave>>,
}

/// How much of it is seen, from 0 to 1: it never goes back, though its first word comes later than it.
struct Down(f32);

impl<Message> Unrolling<'_, Message> {
    /// Whether its last word began at `now`; without words, whether it did.
    fn began(&self, now: Instant) -> bool {
        let wave = self.wave.borrow();
        let start = match self.words {
            0 => wave.block_start(self.first),
            words => wave.start(self.first + words - 1),
        };
        start.is_none_or(|start| start <= now)
    }

    /// How much of it is seen at `now`, from 0 to 1.
    fn done(&self, now: Instant) -> f32 {
        let Some(start) = self.wave.borrow().block_start(self.first) else {
            return 1.0;
        };
        let passed = now.saturating_duration_since(start).as_secs_f32();
        eased_out((passed / UNROLL.as_secs_f32()).min(1.0))
    }
}

impl<Message> Widget<Message, Theme, Renderer> for Unrolling<'_, Message> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<Down>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(Down(0.0))
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.content));
    }

    fn size(&self) -> Size<iced::Length> {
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
            let down = tree.state.downcast_mut::<Down>();
            down.0 = down.0.max(self.done(*now));
            if self.began(*now) {
                let bounds = layout.bounds();
                self.wave.borrow_mut().reaches(bounds.y + bounds.height);
            }
            if down.0 < 1.0 && layout.bounds().intersects(viewport) {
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
        let content = self.content.as_widget();
        let draw = |renderer: &mut Renderer, seen: &Rectangle| {
            content.draw(&tree.children[0], renderer, theme, style, layout, cursor, seen);
        };
        let done = tree.state.downcast_ref::<Down>().0;
        if done >= 1.0 {
            return draw(renderer, viewport);
        }
        let bounds = layout.bounds();
        let seen = Rectangle { height: bounds.height * done, ..bounds };
        if let Some(seen) = seen.intersection(viewport).filter(|_| done > 0.0) {
            renderer.with_layer(seen, |renderer| draw(renderer, &seen));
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

/// A text that is as high as the lines that began, so what follows it, as the scroll, goes with its
/// words and not ahead of them.
struct Growing<'a, Message> {
    content: Element<'a, Message>,
    wave: Rc<RefCell<Wave>>,
}

impl<Message> Widget<Message, Theme, Renderer> for Growing<'_, Message> {
    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.content));
    }

    fn size(&self) -> Size<iced::Length> {
        self.content.as_widget().size()
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let content = self.content.as_widget_mut();
        let content = content.layout(&mut tree.children[0], renderer, limits);
        let whole = content.size();
        let mut wave = self.wave.borrow_mut();
        let height = wave.taken.map_or(whole.height, |taken| taken.min(whole.height));
        wave.height = height;
        layout::Node::with_children(Size { height, ..whole }, vec![content])
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        let content = self.content.as_widget_mut();
        content.operate(&mut tree.children[0], layout.child(0), renderer, operation);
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
        let top = layout.bounds().y;
        self.wave.borrow_mut().reach = top;
        let content = self.content.as_widget_mut();
        let tree = &mut tree.children[0];
        content.update(tree, event, layout.child(0), cursor, renderer, clipboard, shell, viewport);
        let Event::Window(window::Event::RedrawRequested(now)) = event else {
            return;
        };
        let mut wave = self.wave.borrow_mut();
        let Some(taken) = wave.taken else {
            return;
        };
        let next = wave.starts.iter().find(|start| *start > now).copied();
        // What was there does not tell its end, so it never goes back.
        wave.taken = next.map(|_| taken.max(wave.reach - top));
        if wave.taken != Some(taken) {
            shell.invalidate_layout();
            // What follows its height sees it in the next frame.
            shell.request_redraw_at(*now + SHORT_FRAME);
        }
        if let Some(next) = next {
            shell.request_redraw_at(next.max(*now + SHORT_FRAME));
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
        content.mouse_interaction(&tree.children[0], layout.child(0), cursor, viewport, renderer)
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
        let draw = |renderer: &mut Renderer, seen: &Rectangle| {
            content.draw(&tree.children[0], renderer, theme, style, layout.child(0), cursor, seen);
        };
        let bounds = layout.bounds();
        if self.wave.borrow().taken.is_none() || layout.child(0).bounds().height <= bounds.height {
            return draw(renderer, viewport);
        }
        // Only its end is cut: the blur goes a bit out of the other sides.
        let bottom = bounds.y + bounds.height + BLUR;
        let seen = Rectangle { height: (bottom - viewport.y).max(0.0), ..*viewport };
        if let Some(seen) = seen.intersection(viewport) {
            renderer.with_layer(seen, |renderer| draw(renderer, &seen));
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
        content.overlay(&mut tree.children[0], layout.child(0), renderer, viewport, translation)
    }
}

/// Words side by side that arrive together.
struct Group {
    place: Rectangle,
    start: Instant,
    color: Color,
    span: Span<'static, ()>,
}

impl Group {
    fn joins(&self, place: Rectangle, start: Instant, color: Color, piece: &Piece) -> bool {
        self.place.y == place.y
            && self.color == color
            && start.saturating_duration_since(self.start) < TOGETHER
            && self.span.highlight.is_none()
            && piece.span.highlight.is_none()
    }

    /// `done` of its way, from 0 to 1.
    fn draw(
        &self,
        renderer: &mut Renderer,
        paragraph: &<Renderer as text::Renderer>::Paragraph,
        origin: Vector,
        done: f32,
        viewport: &Rectangle,
    ) {
        if let Some(highlight) = self.span.highlight {
            let padding = self.span.padding;
            let bounds = Rectangle::new(
                self.place.position() - Vector::new(padding.left, padding.top),
                self.place.size() + Size::new(padding.x(), padding.y()),
            );
            let Background::Color(color) = highlight.background else {
                return;
            };
            let quad = Quad { bounds, border: highlight.border, ..Quad::default() };
            renderer.fill_quad(quad, color.scale_alpha(done));
        }
        let mut copy = |to: Vector, alpha: f32| {
            if let Some(seen) = (self.place + to).intersection(viewport) {
                let color = self.color.scale_alpha(alpha);
                renderer.fill_paragraph(paragraph, Point::ORIGIN + origin + to, color, seen);
            }
        };
        // It is sharp before it is whole: near its place the copies would look bold.
        let blur = BLUR * (1.0 - done).powf(1.6);
        if blur < 0.35 {
            return copy(Vector::ZERO, done);
        }
        // Together they cover as much as one drawn `done`.
        let alpha = 1.0 - (1.0 - done).powf(1.0 / COPIES as f32);
        for index in 0..COPIES {
            // Spread evenly over a circle, as the seeds of a sunflower.
            let (sin, cos) = (TAU * 0.618_034 * index as f32).sin_cos();
            let far = blur * ((index as f32 + 0.5) / COPIES as f32).sqrt();
            copy(Vector::new(cos * far, sin * far), alpha);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn starts(wave: &Wave, now: Instant) -> Vec<u128> {
        wave.starts.iter().map(|start| start.saturating_duration_since(now).as_millis()).collect()
    }

    #[test]
    fn words_come_one_after_the_other_also_from_one_text_to_the_next() {
        let now = Instant::now();
        let mut wave = Wave::new();
        wave.grow(3, now, true);
        assert_eq!(starts(&wave, now), [0, 45, 90]);
        wave.grow(5, now + Duration::from_millis(50), true);
        assert_eq!(starts(&wave, now), [0, 45, 90, 135, 180]);
        wave.grow(5, now + Duration::from_secs(2), true);
        assert_eq!((wave.settled(), wave.start(4)), (5, None));
    }

    #[test]
    fn a_fast_agent_makes_the_wave_faster_but_never_sudden() {
        let now = Instant::now();
        let last = |words: usize| {
            let mut wave = Wave::new();
            wave.grow(words, now, true);
            assert!(wave.starts.iter().is_sorted());
            wave.starts.back().unwrap().duration_since(now)
        };
        assert_eq!(last(11), STEP * 10);
        assert!(last(60) <= LAG);
        assert_eq!(last(501), FASTEST * 500, "told in one go");
    }

    #[test]
    fn a_steady_agent_is_never_far_ahead_of_its_words() {
        let start = Instant::now();
        let mut wave = Wave::new();
        // As Claude Code tells it: some 60 words a second.
        for flush in 1..400 {
            let now = start + Duration::from_millis(50) * flush;
            wave.grow(3 * flush as usize, now, true);
            assert!(*wave.starts.back().unwrap() <= now + LAG + STEP);
            assert!(wave.starts.iter().is_sorted());
        }
    }

    #[test]
    fn a_mark_that_closes_takes_only_the_last_words() {
        let now = Instant::now();
        let mut wave = Wave::new();
        wave.grow(4, now, true);
        wave.grow(3, now, true);
        assert_eq!((starts(&wave, now), wave.settled()), (vec![0, 45, 90], 0));
        wave.grow(0, now, true);
        assert_eq!((wave.starts.len(), wave.settled()), (0, 0));
    }

    #[test]
    fn a_text_that_was_there_has_no_new_words_until_it_grows() {
        let now = Instant::now();
        let mut wave = Wave::default();
        wave.grow(4, now, true);
        assert_eq!(wave.start(3), None);
        wave.grow(5, now, true);
        assert_eq!((wave.start(3), wave.start(4)), (None, Some(now)));
        wave.grow(9, now, false);
        assert_eq!(wave.start(8), None);
    }

    #[test]
    fn a_block_comes_with_its_first_word_or_after_the_last_one() {
        let now = Instant::now();
        let mut wave = Wave::new();
        wave.grow(3, now, true);
        assert_eq!(wave.block_start(1), wave.start(1));
        assert_eq!(wave.block_start(3), Some(now + STEP * 3), "it has no words yet");
        wave.grow(3, now + ARRIVAL + LAG, true);
        assert_eq!(wave.block_start(3), None);
    }

    #[test]
    fn a_word_goes_with_the_space_after_it_and_inline_code_is_one() {
        let span = |text: &'static str| Span::<'static, markdown::Uri>::new(text);
        let split = |span: &Span<'static, markdown::Uri>| words(span).map(str::to_owned).collect::<Vec<_>>();
        assert_eq!(split(&span("one two\nthree ")), ["one ", "two\n", "three "]);
        assert_eq!(split(&span(" one")), [" ", "one"]);
        assert_eq!(split(&span("one two").background(Color::BLACK)), ["one two"]);
    }

    #[test]
    fn only_the_last_reply_has_words_on_their_way() {
        let waves = Waves::default();
        assert!(waves.of(2, 0, false).is_none(), "it ended before");
        waves.begin(4);
        let wave = waves.of(4, 0, true).unwrap();
        assert_eq!(wave.borrow().total, Some(0));
        assert!(waves.of(4, 0, false).is_some(), "its last words still come as it ends");
        assert!(waves.of(4, 3, false).is_none());
        waves.settle();
        assert_eq!(waves.of(4, 0, true).unwrap().borrow().total, None);
        waves.see(4);
        assert_eq!(waves.of(4, 2, true).unwrap().borrow().total, Some(0));
    }
}
