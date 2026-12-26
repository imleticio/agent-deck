//! A window kept between messages, without a screen: unlike `iced_test`'s `Simulator`, its widgets
//! keep their state (the scroll), and widget operations and clipboard writes are carried out.

use std::time::Duration;

use iced::advanced::renderer::Headless;
use iced::advanced::widget::operation::{Outcome, Scrollable, black_box};
use iced::advanced::widget::{Id, Operation};
use iced::event::Status;
use iced::futures::StreamExt;
use iced::keyboard;
use iced::mouse::{self, ScrollDelta};
use iced::{Event, Point, Rectangle, Size, Task, Vector};
use iced_runtime::futures::BoxStream;
use iced_runtime::user_interface::{Cache, State, UserInterface};
use iced_runtime::{Action, clipboard};
use iced_test::Selector;
use iced_test::selector::Bounded;
use talo_app::{App, Message};

/// How long a task may stay silent before the window goes on without it.
const SILENCE: Duration = Duration::from_millis(100);

pub struct Window {
    pub app: App,
    pub copied: Vec<String>,
    size: Size,
    cache: Option<Cache>,
    renderer: iced::Renderer,
    /// Tasks still running (`Copied`'s timer).
    running: Vec<BoxStream<Action<Message>>>,
}

impl Window {
    pub async fn open(app: App, size: Size) -> Self {
        let renderer = <iced::Renderer as Headless>::new(
            iced::Font::with_name("Fira Sans"),
            16.0.into(),
            None,
        )
        .await
        .expect("a headless renderer");
        let mut window = Self {
            app,
            copied: Vec::new(),
            size,
            cache: Some(Cache::default()),
            renderer,
            running: Vec::new(),
        };
        window.resize(size).await;
        window
    }

    pub async fn resize(&mut self, size: Size) {
        self.size = size;
        let id = iced::window::Id::unique();
        self.send(Message::WindowResized(id, size)).await;
    }

    pub async fn send(&mut self, message: Message) {
        let task = self.app.update(message);
        self.settle(task).await;
    }

    pub async fn wheel(&mut self, y: f32) {
        let at = Point::new(self.size.width * 0.7, self.size.height * 0.3);
        self.wheel_at(at, y).await;
    }

    pub async fn wheel_at(&mut self, at: Point, y: f32) {
        let event = mouse::Event::WheelScrolled {
            delta: ScrollDelta::Pixels { x: 0.0, y },
        };
        let messages = self.frame(at, &[Event::Mouse(event)]);
        self.send_all(messages).await;
    }

    pub async fn click(&mut self, at: Point) {
        let events = [
            mouse::Event::ButtonPressed(mouse::Button::Left),
            mouse::Event::ButtonReleased(mouse::Button::Left),
        ]
        .map(Event::Mouse);
        let messages = self.frame(at, &events);
        self.send_all(messages).await;
    }

    /// One event of the mouse at a point, such as the press that starts a drag.
    pub async fn mouse(&mut self, at: Point, event: mouse::Event) {
        let messages = self.frame(at, &[Event::Mouse(event)]);
        self.send_all(messages).await;
    }

    /// Writes `text` where the focus is.
    pub async fn write(&mut self, text: &str) {
        for letter in text.chars().map(|letter| letter.to_string()) {
            let key = keyboard::Key::Character(letter.as_str().into());
            let event = Event::Keyboard(keyboard::Event::KeyPressed {
                modified_key: key.clone(),
                key,
                physical_key: keyboard::key::Physical::Unidentified(
                    keyboard::key::NativeCode::Unidentified,
                ),
                location: keyboard::Location::Standard,
                modifiers: keyboard::Modifiers::empty(),
                text: Some(letter.as_str().into()),
                repeat: false,
            });
            let messages = self.frame(Point::new(-1.0, -1.0), &[event]);
            self.send_all(messages).await;
        }
    }

    /// Clicks what `selector` finds, which must be visible.
    pub async fn press<S>(&mut self, selector: S)
    where
        S: Selector + Send,
        S::Output: Bounded + Clone + Send,
    {
        let bounds = self.visible(selector).expect("it is visible");
        self.click(bounds.center()).await;
    }

    /// Chooses `name` in the menu of the open thread.
    pub async fn pick(&mut self, name: &str) {
        self.press(iced_test::selector::id(talo_app::thread_menu::MORE)).await;
        // It comes out.
        let now = std::time::Instant::now();
        self.next_frame(now);
        self.next_frame(now + Duration::from_secs(1));
        self.press(name.to_owned()).await;
    }

    /// Where on the window what `selector` finds is seen.
    pub fn visible<S>(&mut self, selector: S) -> Option<Rectangle>
    where
        S: Selector + Send,
        S::Output: Bounded + Clone + Send,
    {
        let mut find = selector.find();
        self.operate(&mut black_box(&mut find));
        match find.finish() {
            Outcome::Some(found) => found?.visible_bounds(),
            _ => None,
        }
    }

    /// The place of the first `text` that is seen, though others are not.
    pub fn seen(&mut self, text: &str) -> Option<Rectangle> {
        let mut find = text.to_owned().find_all();
        self.operate(&mut black_box(&mut find));
        match find.finish() {
            Outcome::Some(found) => found.iter().find_map(Bounded::visible_bounds),
            _ => None,
        }
    }

    /// How many times `text` is there, seen or not.
    pub fn count(&mut self, text: &str) -> usize {
        let mut find = text.to_owned().find_all();
        self.operate(&mut black_box(&mut find));
        match find.finish() {
            Outcome::Some(found) => found.len(),
            _ => 0,
        }
    }

    /// The offset of the messages, the height they are seen in, and their whole height.
    pub fn scrolled(&mut self) -> (f32, f32, f32) {
        let mut read = ReadScroll(None);
        self.operate(&mut read);
        read.0.expect("the messages are shown")
    }

    pub fn at_end(&mut self) -> bool {
        let (offset, view, content) = self.scrolled();
        (content - view - offset).abs() < 0.5
    }

    async fn send_all(&mut self, messages: Vec<Message>) {
        let task = self.update_all(messages);
        self.settle(task).await;
    }

    /// As iced does, all the messages of a frame go before their tasks.
    fn update_all(&mut self, messages: Vec<Message>) -> Task<Message> {
        Task::batch(messages.into_iter().map(|message| self.app.update(message)))
    }

    /// Runs `task` and draws until nothing new happens.
    async fn settle(&mut self, task: Task<Message>) {
        self.settle_task(task).await;
        let mut frames = 0;
        // While the side panel slides, each frame has another width to tell.
        let sliding = std::time::Instant::now() + Duration::from_secs(1);
        while frames < 20 {
            if std::time::Instant::now() > sliding {
                frames += 1;
            } else {
                tokio::time::sleep(Duration::from_millis(4)).await;
            }
            // What changes its size as it is drawn, as a reply that grows, is told in the next frame.
            let nowhere = Point::new(-1.0, -1.0);
            let mut messages = self.frame(nowhere, &[]);
            if messages.is_empty() {
                messages = self.frame(nowhere, &[]);
            }
            if messages.is_empty() {
                return;
            }
            let task = self.update_all(messages);
            self.settle_task(task).await;
        }
        panic!("the window never settles");
    }

    async fn settle_task(&mut self, task: Task<Message>) {
        self.running.extend(iced_runtime::task::into_stream(task));
        self.run_tasks(SILENCE).await;
    }

    /// Runs the pending tasks until each ends or is silent for `silence`.
    async fn run_tasks(&mut self, silence: Duration) {
        let mut waiting = Vec::new();
        while let Some(mut stream) = self.running.pop() {
            loop {
                match tokio::time::timeout(silence, stream.next()).await {
                    Err(_) => {
                        waiting.push(stream);
                        break;
                    }
                    Ok(None) => break,
                    Ok(Some(Action::Output(message))) => {
                        let task = self.app.update(message);
                        self.running.extend(iced_runtime::task::into_stream(task));
                    }
                    Ok(Some(Action::Widget(operation))) => {
                        let mut next = Some(operation);
                        while let Some(mut operation) = next.take() {
                            self.operate(&mut *operation);
                            // What it found is told, and may ask for another one.
                            if let Outcome::Chain(chained) = operation.finish() {
                                next = Some(chained);
                            }
                        }
                    }
                    Ok(Some(Action::Clipboard(clipboard::Action::Write { contents, .. }))) => {
                        self.copied.push(contents);
                    }
                    Ok(Some(_)) => {}
                }
            }
        }
        self.running = waiting;
    }

    /// Waits for the tasks left running.
    pub async fn wait(&mut self, silence: Duration) {
        self.run_tasks(silence).await;
        self.settle(Task::none()).await;
    }

    /// The next message of `run`, an agent's turn started apart. On a busy machine what the turn
    /// waits for (an answer, a stop) may still be one of the tasks left running.
    pub async fn next(&mut self, run: &mut BoxStream<Message>) -> Option<Message> {
        loop {
            match tokio::time::timeout(SILENCE, run.next()).await {
                Ok(message) => return message,
                Err(_) => self.wait(SILENCE).await,
            }
        }
    }

    /// Gives the app what is left of `run`.
    pub async fn finish(&mut self, mut run: BoxStream<Message>) {
        while let Some(message) = self.next(&mut run).await {
            self.send(message).await;
        }
    }

    /// Whether something moves: a widget asks for another frame at once. A text cursor blinks slower.
    pub fn moves(&mut self) -> bool {
        let now = std::time::Instant::now();
        let next = self.next_frame(now);
        next.is_some_and(|next| next.saturating_duration_since(now) < Duration::from_millis(100))
    }

    /// When a widget asks for the frame after the one drawn at `now`.
    pub fn next_frame(&mut self, now: std::time::Instant) -> Option<std::time::Instant> {
        let cache = self.cache.take().expect("one frame at a time");
        let mut screen =
            UserInterface::build(self.app.view(), self.size, cache, &mut self.renderer);
        let (state, _) = screen.update(
            &[Event::Window(iced::window::Event::RedrawRequested(now))],
            mouse::Cursor::Unavailable,
            &mut self.renderer,
            &mut iced::advanced::clipboard::Null,
            &mut Vec::new(),
        );
        self.cache = Some(screen.into_cache());
        match state {
            State::Updated { redraw_request, .. } => match redraw_request {
                iced::window::RedrawRequest::NextFrame => Some(now),
                iced::window::RedrawRequest::At(at) => Some(at),
                iced::window::RedrawRequest::Wait => None,
            },
            State::Outdated => None,
        }
    }

    /// Presses a key: the widgets get it first, then the app's subscriptions.
    pub async fn key(&mut self, event: keyboard::Event) {
        let nowhere = Point::new(-1.0, -1.0);
        let (mut messages, status) = self.frame_of(nowhere, &[Event::Keyboard(event.clone())]);
        if self.app.title_field().is_some() {
            let id = iced::window::Id::unique();
            let event = Event::Keyboard(event.clone());
            messages.extend(talo_app::rename::title_key(event, status[0], id));
        }
        if status[0] == Status::Ignored {
            messages.extend(talo_app::shortcut(event));
        }
        self.send_all(messages).await;
    }

    fn frame(&mut self, cursor: Point, events: &[Event]) -> Vec<Message> {
        self.frame_of(cursor, events).0
    }

    /// The messages of the widgets, and whether one of them took each event.
    fn frame_of(&mut self, cursor: Point, events: &[Event]) -> (Vec<Message>, Vec<Status>) {
        let mut messages = Vec::new();
        let mut statuses = Vec::new();
        let cache = self.cache.take().expect("one frame at a time");
        let mut screen =
            UserInterface::build(self.app.view(), self.size, cache, &mut self.renderer);
        let redraw = Event::Window(iced::window::Event::RedrawRequested(
            std::time::Instant::now(),
        ));
        for event in events.iter().chain([&redraw]) {
            let (_, status) = screen.update(
                std::slice::from_ref(event),
                mouse::Cursor::Available(cursor),
                &mut self.renderer,
                &mut iced::advanced::clipboard::Null,
                &mut messages,
            );
            statuses.extend(status);
        }
        self.cache = Some(screen.into_cache());
        (messages, statuses)
    }

    fn operate(&mut self, operation: &mut dyn Operation) {
        let cache = self.cache.take().expect("one frame at a time");
        let mut screen =
            UserInterface::build(self.app.view(), self.size, cache, &mut self.renderer);
        screen.operate(&self.renderer, operation);
        self.cache = Some(screen.into_cache());
    }
}

struct ReadScroll(Option<(f32, f32, f32)>);

impl Operation for ReadScroll {
    fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation)) {
        operate(self);
    }

    fn scrollable(
        &mut self,
        id: Option<&Id>,
        bounds: Rectangle,
        content: Rectangle,
        translation: Vector,
        _state: &mut dyn Scrollable,
    ) {
        if id == Some(&Id::new(talo_app::reading::SCROLL)) {
            self.0 = Some((translation.y, bounds.height, content.height));
        }
    }
}

impl Window {
    /// What is seen at `now`, in RGBA at twice the size of the window, and when the next frame is.
    pub fn picture(&mut self, now: std::time::Instant) -> (Vec<u8>, Option<std::time::Instant>) {
        let next = self.next_frame(now);
        let theme = self.app.theme();
        let cache = self.cache.take().expect("one frame at a time");
        let mut screen =
            UserInterface::build(self.app.view(), self.size, cache, &mut self.renderer);
        let base = iced::theme::Base::base(&theme);
        let style = iced::advanced::renderer::Style { text_color: base.text_color };
        screen.draw(&mut self.renderer, &theme, &style, mouse::Cursor::Unavailable);
        self.cache = Some(screen.into_cache());
        let size = Size::new(self.size.width as u32 * 2, self.size.height as u32 * 2);
        (Headless::screenshot(&mut self.renderer, size, 2.0, base.background_color), next)
    }
}
