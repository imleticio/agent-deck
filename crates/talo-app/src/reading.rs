//! Reading the replies (HU #35): the messages follow the new text unless you scrolled up, and
//! `Copy`, `Copied`, `Jump to latest` and the links.

use std::ffi::OsString;
use std::process::Command;
use std::time::Duration;

use iced::widget::scrollable::{AbsoluteOffset, Viewport};
use iced::widget::{button, container, operation, row, sensor, space, text};
use iced::{Center, Element, Fill, Padding, Task};

use crate::icons::{Icon, icon};
use crate::{App, Message, Screen, off_thread, styles, theme};

/// The id of the messages' scrollable.
pub const SCROLL: &str = "messages-scroll";

/// How far from the end still counts as being at the end.
pub const END_MARGIN: f32 = 48.0;

/// How long `Copied` shows.
pub const COPIED_FOR: Duration = Duration::from_secs(2);

pub const JUMP: &str = "Jump to latest";
pub const BLOCKED_LINK: &str = "Only http and https links can be opened.";

/// Where the messages are scrolled to.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Position {
    /// From the start of the messages to the first visible point.
    pub offset: f32,
    /// The height of the visible part.
    pub view: f32,
    /// The height of all the messages.
    pub content: f32,
}

impl Position {
    /// How much is below the visible part.
    fn distance(self) -> f32 {
        (self.content - self.view - self.offset).max(0.0)
    }
}

impl From<Viewport> for Position {
    fn from(viewport: Viewport) -> Self {
        Self {
            offset: viewport.absolute_offset().y,
            view: viewport.bounds().height,
            content: viewport.content_bounds().height,
        }
    }
}

/// Whether the messages follow the new text, decided from what their scrollable reports.
#[derive(Debug, Clone, PartialEq)]
pub struct Follow {
    following: bool,
    last: Option<Position>,
    view: f32,
    content: f32,
}

impl Default for Follow {
    fn default() -> Self {
        Self {
            following: true,
            last: None,
            view: 0.0,
            content: 0.0,
        }
    }
}

impl Follow {
    pub fn following(&self) -> bool {
        self.following
    }

    /// The messages moved, or they or their space changed size. `true`: go to the end again.
    pub fn moved(&mut self, now: Position) -> bool {
        let last = self.last.replace(now);
        let at_end = now.distance() <= END_MARGIN;
        let resized = last.is_none_or(|last| last.view != now.view || last.content != now.content);
        if !self.following || !resized {
            self.following = at_end;
            return false;
        }
        // Text arrived while scrolling up: the new text alone never moves the start down.
        if !at_end && last.is_some_and(|last| now.offset < last.offset) {
            self.following = false;
            return false;
        }
        now.distance() > 0.0
    }

    /// The messages (`content`) or their space (`view`) changed height. The scrollable says nothing
    /// while everything fits, nor when it stops fitting at the place it had before, so this comes
    /// from sensors. `true`: go to the end again.
    fn sized(&mut self, view: f32, content: f32) -> bool {
        let fitted = self.content <= self.view;
        let fits = content <= view;
        (self.view, self.content) = (view, content);
        if fits {
            self.following = true;
            self.last = None;
        }
        fitted && !fits && self.following
    }

    /// Puts the messages back where they were, in a scrollable that starts again from 0.
    fn restore(&mut self) -> Task<Message> {
        let last = self.last.take();
        match last.filter(|_| !self.following) {
            Some(last) => operation::scroll_to(
                SCROLL,
                AbsoluteOffset {
                    x: 0.0,
                    y: last.offset,
                },
            ),
            None => operation::snap_to_end(SCROLL),
        }
    }
}

/// What a `Copy` copies, by its place in the open thread.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CopyKey {
    Message(usize),
    /// The `block`th code block of a message, in reading order.
    Code {
        message: usize,
        block: usize,
    },
}

#[derive(Debug, Clone)]
pub enum Event {
    Moved(Position),
    /// The height of the messages, and of their space.
    Content(f32),
    View(f32),
    /// `Jump to latest`.
    Jump,
    Copy {
        key: CopyKey,
        text: String,
    },
    /// The time of the `copy`th `Copied` ended.
    CopyEnded {
        copy: u64,
    },
    LinkFailed {
        conversation_id: String,
        error: String,
    },
}

/// How the open thread is being read.
#[derive(Debug)]
pub(crate) struct Reading {
    follow: Follow,
    /// The `Copy` that shows `Copied`.
    copied: Option<CopyKey>,
    /// How many copies were made, so an old timer does not end a newer `Copied`.
    copies: u64,
    /// Why the last link was not opened.
    link_error: Option<String>,
    /// The program that opens a URL in the browser.
    link_opener: OsString,
}

impl Default for Reading {
    fn default() -> Self {
        Self {
            follow: Follow::default(),
            copied: None,
            copies: 0,
            link_error: None,
            link_opener: if cfg!(target_os = "macos") {
                "/usr/bin/open".into()
            } else {
                "xdg-open".into()
            },
        }
    }
}

impl Reading {
    pub(crate) fn copied(&self) -> Option<CopyKey> {
        self.copied
    }

    pub(crate) fn link_error(&self) -> Option<&str> {
        self.link_error.as_deref()
    }

    /// Another thread opens: at its end, without the notices of the previous one.
    pub(crate) fn open(&mut self) -> Task<Message> {
        self.copied = None;
        self.go_to_end()
    }

    /// Goes to the end and follows, as after sending.
    pub(crate) fn go_to_end(&mut self) -> Task<Message> {
        self.link_error = None;
        self.follow = Follow {
            following: true,
            last: None,
            ..self.follow
        };
        operation::snap_to_end(SCROLL)
    }
}

impl App {
    /// The app opening links with `program` instead of the system's own.
    pub fn with_link_opener(mut self, program: impl Into<OsString>) -> Self {
        self.reading.link_opener = program.into();
        self
    }

    /// Where the open thread is in the window: `None` when it is not shown. When it changes, iced
    /// builds its scrollable again, at the start.
    pub(crate) fn thread_place(&self) -> Option<bool> {
        (self.chat.is_some() && self.screen == Screen::Chat).then(|| self.sidebar_width().is_some())
    }

    pub(crate) fn restore_reading(&mut self) -> Task<Message> {
        self.reading.follow.restore()
    }

    pub(crate) fn read(&mut self, event: Event) -> Task<Message> {
        let reading = &mut self.reading;
        match event {
            Event::Moved(position) => {
                if reading.follow.moved(position) {
                    return operation::snap_to_end(SCROLL);
                }
            }
            Event::Content(height) => {
                if reading.follow.sized(reading.follow.view, height) {
                    return operation::snap_to_end(SCROLL);
                }
            }
            Event::View(height) => {
                if reading.follow.sized(height, reading.follow.content) {
                    return operation::snap_to_end(SCROLL);
                }
            }
            Event::Jump => {
                reading.follow.following = true;
                return operation::snap_to_end(SCROLL);
            }
            Event::Copy { key, text } => {
                reading.copied = Some(key);
                reading.copies += 1;
                let copy = reading.copies;
                return Task::batch([
                    iced::clipboard::write(text),
                    Task::perform(off_thread(|| std::thread::sleep(COPIED_FOR)), move |_| {
                        Message::Reading(Event::CopyEnded { copy })
                    }),
                ]);
            }
            Event::CopyEnded { copy } => {
                if copy == reading.copies {
                    reading.copied = None;
                }
            }
            Event::LinkFailed {
                conversation_id,
                error,
            } => {
                if self.selected() == Some(conversation_id.as_str()) {
                    self.reading.link_error = Some(format!("Could not open the link: {error}"));
                }
            }
        }
        Task::none()
    }

    /// Opens `link` in the browser if it is a web address.
    pub(crate) fn open_link(&mut self, link: &str) -> Task<Message> {
        let Some(conversation_id) = self.selected().map(str::to_owned) else {
            return Task::none();
        };
        let Some(url) = web_address(link) else {
            self.reading.link_error = Some(BLOCKED_LINK.into());
            return Task::none();
        };
        self.reading.link_error = None;
        let program = self.reading.link_opener.clone();
        Task::perform(off_thread(move || open(program, &url)), |result| {
            result.unwrap_or_else(|| Err("the opener stopped".into()))
        })
        .then(move |result| match result {
            Ok(()) => Task::none(),
            Err(error) => Task::done(Message::Reading(Event::LinkFailed {
                conversation_id: conversation_id.clone(),
                error,
            })),
        })
    }

    /// `messages` in their scrollable, with `Jump to latest` over its end when they are not there.
    pub(crate) fn scroll_view<'a>(
        &'a self,
        messages: impl Into<Element<'a, Message>>,
    ) -> Element<'a, Message> {
        let p = self.palette;
        let messages =
            sensor(messages).on_resize(|size| Message::Reading(Event::Content(size.height)));
        let messages = iced::widget::scrollable(messages)
            .id(SCROLL)
            .on_scroll(|viewport| Message::Reading(Event::Moved(viewport.into())))
            .style(styles::scrollbar(p))
            .width(Fill)
            .height(Fill);
        let messages =
            sensor(messages).on_resize(|size| Message::Reading(Event::View(size.height)));
        let jump: Element<'a, Message> = if self.reading.follow.following() {
            space().into()
        } else {
            let label = row![
                icon(Icon::ArrowDown, 14.0, p.foreground),
                text(JUMP).size(12)
            ]
            .spacing(6)
            .align_y(Center);
            container(
                button(label)
                    .padding([6, 12])
                    .style(styles::floating(p))
                    .on_press(Message::Reading(Event::Jump)),
            )
            .center_x(Fill)
            .align_bottom(Fill)
            .padding(Padding::ZERO.bottom(8))
            .into()
        };
        iced::widget::stack![messages, jump]
            .width(Fill)
            .height(Fill)
            .into()
    }
}

/// The `Copy` button of `key`; `text` makes what it copies when it is pressed.
pub(crate) fn copy_button<'a>(
    p: &'static theme::Palette,
    key: CopyKey,
    copied: Option<CopyKey>,
    text: impl Fn() -> String + 'a,
) -> Element<'a, Message> {
    let (glyph, label) = if copied == Some(key) {
        (Icon::Check, "Copied")
    } else {
        (Icon::Copy, "Copy")
    };
    let label = row![
        icon(glyph, 12.0, p.muted_foreground),
        iced::widget::text(label).size(11)
    ]
    .spacing(4)
    .align_y(Center);
    let button = button(label)
        .padding([2, 4])
        .style(styles::ghost(p))
        .on_press_with(move || Message::Reading(Event::Copy { key, text: text() }));
    container(button)
        .id(match key {
            CopyKey::Message(_) => "copy-message",
            CopyKey::Code { .. } => "copy-code",
        })
        .into()
}

/// The code of a block without the line break that ends its last line, which is Markdown's.
pub(crate) fn block_code(code: &str) -> &str {
    code.strip_suffix('\n').unwrap_or(code)
}

/// `link` if it is an absolute http or https URL.
pub fn web_address(link: &str) -> Option<String> {
    let url = url::Url::parse(link).ok()?;
    matches!(url.scheme(), "http" | "https").then(|| url.into())
}

/// Runs `program` with `url` as its only argument, without a shell.
fn open(program: OsString, url: &str) -> Result<(), String> {
    let output = Command::new(program)
        .arg(url)
        .output()
        .map_err(|error| error.to_string())?;
    if output.status.success() {
        return Ok(());
    }
    let reason = String::from_utf8_lossy(&output.stderr);
    Err(match reason.trim() {
        "" => output.status.to_string(),
        reason => reason.to_owned(),
    })
}
