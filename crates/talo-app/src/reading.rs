//! Reading the replies (HU #35): the messages follow the new text unless you scrolled up, and
//! `Copy`, `Copied`, `Jump to latest` and the links.

use std::ffi::OsString;
use std::process::Command;
use std::time::{Duration, Instant};

use iced::mouse::ScrollDelta;
use iced::widget::scrollable::{AbsoluteOffset, Viewport};
use iced::widget::{button, container, mouse_area, operation, row, sensor, space, text};
use iced::{Center, Element, Fill, Padding, Task};

use crate::icons::{Icon, icon};
use crate::{App, Message, Screen, off_thread, styles, theme};

/// The id of the messages' scrollable.
pub const SCROLL: &str = "messages-scroll";

/// That of the conversation beside the thread.
pub const SIDE_SCROLL: &str = "side-messages-scroll";

/// How far from the end still counts as being at the end.
pub const END_MARGIN: f32 = 48.0;

/// How long `Copied` shows.
pub const COPIED_FOR: Duration = Duration::from_secs(2);

/// The steps of a finger that scrolls up come closer than this.
const REST: Duration = Duration::from_millis(300);

/// What iced's scrollable moves per line of the wheel.
const LINE: f32 = 60.0;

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
    /// The heights the sensors gave (view and content), and the ones judged last, which do not
    /// include what changed in the current frame.
    view: f32,
    content: f32,
    judged: (f32, f32),
    /// How much was scrolled up since the end, over the returns to it made meanwhile.
    up: f32,
    /// When it was scrolled up last.
    climbed: Option<Instant>,
    /// A return to the end was asked for and has not been seen yet.
    returning: bool,
}

impl Default for Follow {
    fn default() -> Self {
        Self {
            following: true,
            last: None,
            view: 0.0,
            content: 0.0,
            judged: (0.0, 0.0),
            up: 0.0,
            climbed: None,
            returning: false,
        }
    }
}

impl Follow {
    pub fn following(&self) -> bool {
        self.following
    }

    /// Follows from the end, whatever was reported before.
    fn restart(&mut self) {
        *self = Self {
            view: self.view,
            content: self.content,
            judged: self.judged,
            ..Self::default()
        };
    }

    /// Stays here until a return to the end.
    fn stay(&mut self) {
        self.following = false;
        self.up = 0.0;
        self.returning = false;
    }

    /// The messages moved, or they or their space changed size. `true`: go to the end again.
    pub fn moved(&mut self, now: Position) -> bool {
        let last = self.last.replace(now);
        let distance = now.distance();
        let resized = match last {
            Some(last) => last.view != now.view || last.content != now.content,
            // Nothing is reported when it goes back to the place it had before everything fitted,
            // so with the sizes already known this is a scroll, unless it starts again from 0.
            None => now.offset == 0.0 || self.judged != (now.view, now.content),
        };
        let up = match last {
            Some(last) => last.offset - now.offset,
            None if resized => 0.0,
            None => distance,
        };
        if !self.following {
            // At less than the margin after going up slowly, only going down follows again.
            self.following = distance == 0.0 || (distance <= END_MARGIN && up < 0.0);
            return false;
        }
        // It may have been scrolled up again in the same frame, so it is not always at the end.
        let returned = (distance == 0.0 || up < 0.0) && std::mem::take(&mut self.returning);
        let climbing = self.climbed.is_some_and(|last| last.elapsed() < REST);
        // A step up in the same frame that took it to the end: all it is away from there.
        let was_at_end = last.is_some_and(|last| last.distance() == 0.0);
        let carried = up < 0.0 && if resized { was_at_end } else { returned };
        if distance > 0.0 && (up > 0.0 || carried) {
            self.up += if carried { distance } else { up };
            self.climbed = Some(Instant::now());
        } else if !(returned || resized && climbing) && (up < 0.0 || distance == 0.0) {
            // A long reply grows many times between two steps up, and the end goes down with it: that is
            // neither a rest nor a step down.
            self.up = 0.0;
        }
        // Each new line returns to the end, so what was scrolled up between them adds up.
        if self.up > END_MARGIN || (!resized && distance > END_MARGIN) {
            self.stay();
            return false;
        }
        if resized && distance > 0.0 {
            self.returning = true;
            return true;
        }
        false
    }

    /// The messages or their space changed height. The scrollable says nothing while everything
    /// fits, nor when it stops fitting at the place it had before, so this comes from sensors.
    /// `true`: go to the end again.
    fn sized(&mut self) -> bool {
        let fits = self.content <= self.view;
        let (view, content) = std::mem::replace(&mut self.judged, (self.view, self.content));
        let fitted = content <= view;
        if fits {
            self.restart();
        }
        fitted && !fits && self.following
    }

    /// Puts the messages back where they were, in a scrollable that starts again from 0.
    fn restore(&mut self, scroll: &'static str) -> Task<Message> {
        let last = self.last.take();
        match last.filter(|_| !self.following) {
            Some(last) => operation::scroll_to(
                scroll,
                AbsoluteOffset {
                    x: 0.0,
                    y: last.offset,
                },
            ),
            None => operation::snap_to_end(scroll),
        }
    }
}

/// What a `Copy` copies, by its place in the open thread.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CopyKey {
    Message(usize),
    /// The `block`th code block, in reading order, of the text at `item` of a message.
    Code {
        message: usize,
        item: usize,
        block: usize,
    },
    /// The output of the command at `item` of a message.
    Output {
        message: usize,
        item: usize,
    },
}

#[derive(Debug, Clone)]
pub enum Event {
    Moved(Position),
    /// The height of the messages, and of their space.
    Content(f32),
    View(f32),
    /// Both heights of the frame are known.
    Sized,
    /// `Jump to latest`.
    Jump,
    /// The wheel over `Jump to latest`, which covers the messages.
    Wheel(ScrollDelta),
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
    /// The id of its scrollable.
    scroll: &'static str,
    follow: Follow,
    /// The `Copy` that shows `Copied`.
    copied: Option<CopyKey>,
    /// How many copies were made, so an old timer does not end a newer `Copied`.
    copies: u64,
    /// Why the last link was not opened.
    link_error: Option<String>,
    /// The program that opens a URL in the browser.
    pub(crate) link_opener: OsString,
}

impl Default for Reading {
    fn default() -> Self {
        Self {
            scroll: SCROLL,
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
    /// Of the conversation beside the thread.
    pub(crate) fn beside() -> Self {
        Self { scroll: SIDE_SCROLL, ..Self::default() }
    }

    /// Opens links as `other` does.
    pub(crate) fn set_opener(&mut self, other: &Self) {
        self.link_opener.clone_from(&other.link_opener);
    }

    pub(crate) fn copied(&self) -> Option<CopyKey> {
        self.copied
    }

    pub(crate) fn link_error(&self) -> Option<&str> {
        self.link_error.as_deref()
    }

    pub(crate) fn following(&self) -> bool {
        self.follow.following()
    }

    /// What is on screen stays there, whatever changes below. A scrollable sent to its end goes
    /// with it until it is told another place.
    pub(crate) fn stay(&mut self) -> Task<Message> {
        self.follow.stay();
        let end = (self.follow.content - self.follow.view).max(0.0);
        let y = self.follow.last.map_or(end, |last| last.offset);
        operation::scroll_to(self.scroll, AbsoluteOffset { x: 0.0, y })
    }

    /// Another thread opens: at its end, without the notices of the previous one.
    pub(crate) fn open(&mut self) -> Task<Message> {
        self.copied = None;
        self.go_to_end()
    }

    /// Goes to the end and follows, as after sending.
    pub(crate) fn go_to_end(&mut self) -> Task<Message> {
        self.link_error = None;
        self.follow.restart();
        operation::snap_to_end(self.scroll)
    }

    pub(crate) fn restore(&mut self) -> Task<Message> {
        self.follow.restore(self.scroll)
    }

    pub(crate) fn read(&mut self, event: Event) -> Task<Event> {
        match event {
            Event::Moved(position) => {
                if self.follow.moved(position) {
                    return operation::snap_to_end(self.scroll);
                }
            }
            // Judged together: one alone is compared with the other's old height.
            Event::Content(height) => {
                self.follow.content = height;
                return Task::done(Event::Sized);
            }
            Event::View(height) => {
                self.follow.view = height;
                return Task::done(Event::Sized);
            }
            Event::Sized => {
                if self.follow.sized() {
                    return operation::snap_to_end(self.scroll);
                }
            }
            Event::Jump => {
                self.follow.restart();
                return operation::snap_to_end(self.scroll);
            }
            Event::Wheel(delta) => {
                let y = match delta {
                    ScrollDelta::Lines { y, .. } => y * LINE,
                    ScrollDelta::Pixels { y, .. } => y,
                };
                return operation::scroll_by(self.scroll, AbsoluteOffset { x: 0.0, y: -y });
            }
            Event::Copy { key, text } => {
                self.copied = Some(key);
                self.copies += 1;
                let copy = self.copies;
                return Task::batch([
                    iced::clipboard::write(text),
                    Task::perform(off_thread(|| std::thread::sleep(COPIED_FOR)), move |_| {
                        Event::CopyEnded { copy }
                    }),
                ]);
            }
            Event::CopyEnded { copy } => {
                if copy == self.copies {
                    self.copied = None;
                }
            }
            Event::LinkFailed { error, .. } => self.link_error = Some(could_not_open(&error)),
        }
        Task::none()
    }

    /// Opens `link`, of `conversation_id`, in the browser if it is a web address.
    pub(crate) fn open_link(&mut self, conversation_id: String, link: &str) -> Task<Event> {
        let url = match web_address(link) {
            Ok(url) => url,
            Err(notice) => {
                self.link_error = Some(notice);
                return Task::none();
            }
        };
        self.link_error = None;
        let program = self.link_opener.clone();
        Task::perform(off_thread(move || open(program, &url)), |result| {
            result.unwrap_or_else(|| Err("the opener stopped".into()))
        })
        .then(move |result| match result {
            Ok(()) => Task::none(),
            Err(error) => Task::done(Event::LinkFailed {
                conversation_id: conversation_id.clone(),
                error,
            }),
        })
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
        self.reading.restore()
    }

    pub(crate) fn read(&mut self, event: Event) -> Task<Message> {
        if let Event::LinkFailed { conversation_id, .. } = &event
            && self.selected() != Some(conversation_id.as_str())
        {
            return Task::none();
        }
        self.reading.read(event).map(Message::Reading)
    }

    /// Opens `link` in the browser if it is a web address.
    pub(crate) fn open_link(&mut self, link: &str) -> Task<Message> {
        let Some(conversation_id) = self.selected().map(str::to_owned) else {
            return Task::none();
        };
        self.reading.open_link(conversation_id, link).map(Message::Reading)
    }

    /// `messages` in their scrollable, with `Jump to latest` over its end when they are not there.
    pub(crate) fn scroll_view<'a>(
        &'a self,
        reading: &'a Reading,
        messages: impl Into<Element<'a, Message>>,
    ) -> Element<'a, Message> {
        let p = self.palette;
        let messages =
            sensor(messages).on_resize(|size| Message::Reading(Event::Content(size.height)));
        let messages = iced::widget::scrollable(messages)
            .id(reading.scroll)
            .on_scroll(|viewport| Message::Reading(Event::Moved(viewport.into())))
            .style(styles::scrollbar(p))
            .width(Fill)
            .height(Fill);
        let messages =
            sensor(messages).on_resize(|size| Message::Reading(Event::View(size.height)));
        let jump: Element<'a, Message> = if reading.follow.following() {
            space().into()
        } else {
            let label = row![
                icon(Icon::ArrowDown, 14.0, p.foreground),
                text(JUMP).size(12)
            ]
            .spacing(6)
            .align_y(Center);
            let button = button(label)
                .padding([6, 12])
                .style(styles::floating(p))
                .on_press(Message::Reading(Event::Jump));
            container(mouse_area(button).on_scroll(|delta| Message::Reading(Event::Wheel(delta))))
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
            CopyKey::Output { .. } => "copy-output",
        })
        .into()
}

/// The code of a block without the line break that ends its last line, which is Markdown's.
pub(crate) fn block_code(code: &str) -> &str {
    code.strip_suffix('\n').unwrap_or(code)
}

/// `link` if it is a valid absolute http or https URL, else what to say about it.
fn web_address(link: &str) -> Result<String, String> {
    let web = |scheme: &str| {
        ["http", "https"]
            .iter()
            .any(|web| scheme.eq_ignore_ascii_case(web))
    };
    match url::Url::parse(link) {
        Ok(url) if web(url.scheme()) => Ok(url.into()),
        Err(error) if web(link.split(':').next().unwrap_or_default().trim()) => {
            Err(could_not_open(&error.to_string()))
        }
        _ => Err(BLOCKED_LINK.into()),
    }
}

fn could_not_open(error: &str) -> String {
    format!("Could not open the link: {error}")
}

/// Runs `program` with `url` as its only argument, without a shell.
pub(crate) fn open(program: OsString, url: &str) -> Result<(), String> {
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
