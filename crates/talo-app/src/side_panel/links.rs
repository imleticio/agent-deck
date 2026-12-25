//! The issues and pull requests linked to the thread: a field to paste the next one, and each with its
//! title and its state on GitHub.

use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::time::{Duration, Instant};

use iced::widget::{button, column, container, row, scrollable, space, text, text_input};
use iced::{Center, Element, Fill, Padding, Task};
use talo_core::errors::AppError;
use talo_core::github::{GitHubLink, LinkedItem, linked_item};
use talo_core::worktrees::pause;

use super::pull_request::{FEW, MOMENT, RETRY, Said, look, quiet_button};
use super::{At, TabId};
use crate::field_keys::field_keys;
use crate::icons::{Icon, icon};
use crate::{App, Message, medium, motion, ring, styles};

/// What the empty field shows.
pub const PASTE: &str = "Paste a GitHub link or #123";
pub const EMPTY: &str = "No linked items yet";
/// In a thread that is not saved.
pub const NOT_SAVED: &str = "Send a message first to link issues and pull requests";

/// Longer than a line takes to fold.
const FOLDED: Duration = Duration::from_millis(280);

#[derive(Debug, Clone)]
pub enum Event {
    /// The links of the thread, as they are kept.
    Listed {
        tab: TabId,
        request: u64,
        result: Result<Vec<GitHubLink>, AppError>,
    },
    /// Reading them takes more than a moment.
    Slow { tab: TabId, request: u64 },
    /// What GitHub said of one in the `request`th read.
    Item {
        tab: TabId,
        request: u64,
        link: GitHubLink,
        result: Result<LinkedItem, AppError>,
    },
    /// `Refresh` or `Retry`.
    Refresh(TabId),
    Edit(TabId, String),
    /// Links what is written.
    Add(TabId),
    Added {
        tab: TabId,
        result: Result<GitHubLink, AppError>,
    },
    /// The line of a new one was drawn folded: it unfolds.
    Unfold { tab: TabId, link: GitHubLink },
    Unlink { tab: TabId, link: GitHubLink },
    /// It is not kept any more, and its line folded.
    Unlinked {
        tab: TabId,
        link: GitHubLink,
        result: Result<(), AppError>,
    },
}

struct Line {
    link: GitHubLink,
    /// The last that GitHub said, and why it says nothing now.
    item: Option<LinkedItem>,
    error: Option<String>,
    /// It is here: one that comes unfolds, and one that goes folds.
    open: bool,
}

impl Line {
    fn new(link: GitHubLink, open: bool) -> Self {
        Self { link, item: None, error: None, open }
    }

    fn key(&self) -> u64 {
        let mut hasher = DefaultHasher::new();
        self.link.hash(&mut hasher);
        hasher.finish()
    }
}

#[derive(Default)]
struct Tab {
    thread: String,
    folder: Option<String>,
    /// The number of the last read: what answers another one is late.
    request: u64,
    /// The answers it waits for.
    waiting: usize,
    slow: bool,
    last: Option<Instant>,
    /// `None`: not read yet.
    lines: Option<Vec<Line>>,
    /// Why they could not be read.
    error: Option<String>,
    field: String,
    adding: bool,
    /// Why the last one was not linked, or not unlinked.
    wrong: Said,
}

impl Tab {
    fn line(&mut self, link: &GitHubLink) -> Option<&mut Line> {
        self.lines.as_mut()?.iter_mut().find(|line| line.link == *link)
    }
}

#[derive(Default)]
pub(crate) struct Links(HashMap<TabId, Tab>);

impl App {
    pub(crate) fn links_event(&mut self, event: Event) -> Task<Message> {
        let core = self.core.clone();
        let tabs = &mut self.side.links.0;
        match event {
            Event::Listed { tab, request, result } => {
                let Some(state) = tabs.get_mut(&tab).filter(|state| state.request == request) else {
                    return Task::none();
                };
                state.slow = false;
                state.waiting = 0;
                match result {
                    Ok(links) => {
                        let lines = links.into_iter().map(|link| Line::new(link, true));
                        state.lines = Some(lines.collect());
                        state.error = None;
                        return self.read_links(tab);
                    }
                    Err(error) => state.error = Some(error.message),
                }
            }
            Event::Slow { tab, request } => {
                if let Some(state) = tabs.get_mut(&tab).filter(|state| state.request == request) {
                    state.slow = state.waiting > 0;
                }
            }
            Event::Item { tab, request, link, result } => {
                let Some(state) = tabs.get_mut(&tab).filter(|state| state.request == request) else {
                    return Task::none();
                };
                state.waiting = state.waiting.saturating_sub(1);
                state.slow &= state.waiting > 0;
                state.last = Some(Instant::now());
                if let Some(line) = state.line(&link) {
                    match result {
                        Ok(item) => (line.item, line.error) = (Some(item), None),
                        Err(error) => line.error = Some(error.message),
                    }
                }
            }
            Event::Refresh(tab) => {
                if tabs.get(&tab).is_some_and(|state| state.waiting == 0) {
                    return self.read_links(tab);
                }
            }
            Event::Edit(tab, text) => {
                if let Some(state) = tabs.get_mut(&tab) {
                    state.field = text;
                    state.wrong.hush();
                }
            }
            Event::Add(tab) => {
                let (Some(core), Some(state)) = (core, tabs.get_mut(&tab)) else {
                    return Task::none();
                };
                if state.adding || state.lines.is_none() || state.field.trim().is_empty() {
                    return Task::none();
                }
                state.adding = true;
                let (thread, folder, text) =
                    (state.thread.clone(), state.folder.clone(), state.field.clone());
                return Task::perform(
                    async move { core.add_link(thread, text, folder).await },
                    move |result| Message::Links(Event::Added { tab, result }),
                );
            }
            Event::Added { tab, result } => {
                let Some(state) = tabs.get_mut(&tab) else { return Task::none() };
                state.adding = false;
                let link = match result {
                    Ok(link) => link,
                    Err(error) => {
                        state.wrong.say(error.message);
                        return Task::none();
                    }
                };
                state.field.clear();
                state.wrong.hush();
                // It may still be folding from when it was unlinked.
                if state.line(&link).is_none()
                    && let Some(lines) = &mut state.lines
                {
                    lines.push(Line::new(link.clone(), false));
                }
                state.waiting += 1;
                let read = read(tab, state.request, link.clone());
                let unfold = Task::perform(pause(motion::SHORT_FRAME), move |()| {
                    Message::Links(Event::Unfold { tab, link: link.clone() })
                });
                return Task::batch([unfold, read]);
            }
            Event::Unfold { tab, link } => {
                if let Some(line) = tabs.get_mut(&tab).and_then(|state| state.line(&link)) {
                    line.open = true;
                }
            }
            Event::Unlink { tab, link } => {
                let (Some(core), Some(state)) = (core, tabs.get_mut(&tab)) else {
                    return Task::none();
                };
                state.wrong.hush();
                let thread = state.thread.clone();
                let Some(line) = state.line(&link).filter(|line| line.open) else {
                    return Task::none();
                };
                line.open = false;
                let gone = link.clone();
                return Task::perform(
                    async move {
                        let result = core.remove_link(thread, gone).await;
                        pause(FOLDED).await;
                        result
                    },
                    move |result| {
                        Message::Links(Event::Unlinked { tab, link: link.clone(), result })
                    },
                );
            }
            Event::Unlinked { tab, link, result } => {
                let Some(state) = tabs.get_mut(&tab) else { return Task::none() };
                match result {
                    // If it is open, it was linked again meanwhile.
                    Ok(()) => {
                        if let Some(lines) = &mut state.lines {
                            lines.retain(|line| line.open || line.link != link);
                        }
                    }
                    Err(error) => {
                        if let Some(line) = state.line(&link) {
                            line.open = true;
                        }
                        state.wrong.say(format!("Could not unlink {}: {error}", link.name()));
                    }
                }
            }
        }
        Task::none()
    }

    /// Reads the links the first time, and then what GitHub says of them, unless it was just asked.
    pub(super) fn links_shown(&mut self, at: &At) -> Task<Message> {
        let Some(thread) = &at.thread else {
            return Task::none();
        };
        let state = self.side.links.0.entry(at.tab).or_default();
        state.thread.clone_from(thread);
        state.folder.clone_from(&at.folder);
        let recent = state.last.is_some_and(|last| last.elapsed() < FEW);
        if state.waiting > 0 || recent {
            return Task::none();
        }
        self.read_links(at.tab)
    }

    fn read_links(&mut self, tab: TabId) -> Task<Message> {
        let (Some(core), Some(state)) = (self.core.clone(), self.side.links.0.get_mut(&tab)) else {
            return Task::none();
        };
        state.request += 1;
        let request = state.request;
        let slow = Task::perform(pause(MOMENT), move |()| {
            Message::Links(Event::Slow { tab, request })
        });
        let Some(lines) = &state.lines else {
            state.waiting = 1;
            let thread = state.thread.clone();
            let list = Task::perform(async move { core.links(thread).await }, move |result| {
                Message::Links(Event::Listed { tab, request, result })
            });
            return Task::batch([list, slow]);
        };
        state.waiting = lines.len();
        let reads = lines.iter().map(|line| read(tab, request, line.link.clone()));
        Task::batch(reads.chain([slow]))
    }

    pub(super) fn links_closed(&mut self, tab: TabId) {
        self.side.links.0.remove(&tab);
    }

    pub(super) fn links_title(&self, _tab: TabId) -> Option<String> {
        None
    }

    pub(super) fn links_view(&self, at: &At) -> Element<'_, Message> {
        if at.thread.is_none() {
            return self.nothing_view(Icon::Link, NOT_SAVED.into(), String::new(), None);
        }
        let Some(state) = self.side.links.0.get(&at.tab) else {
            return space().into();
        };
        let p = self.palette;
        let tab = at.tab;
        let refresh = Message::Links(Event::Refresh(tab));
        let Some(lines) = &state.lines else {
            return match &state.error {
                Some(error) => {
                    let title = "Could not read the linked items".to_owned();
                    self.nothing_view(Icon::Link, title, error.clone(), Some(refresh))
                }
                None => self.waiting_view(state.slow),
            };
        };
        let mut field = text_input(PASTE, &state.field)
            .id("link-field")
            .size(13)
            .padding([7, 10])
            .style(styles::answer_field(p));
        if !state.adding {
            field = field
                .on_input(move |text| Message::Links(Event::Edit(tab, text)))
                .on_submit(Message::Links(Event::Add(tab)));
        }
        let ready = !state.adding && !state.field.trim().is_empty();
        let add = button(text("Link").size(13))
            .padding([7, 12])
            .style(styles::outline(p))
            .on_press_maybe(ready.then_some(Message::Links(Event::Add(tab))));
        let glyph: Element<'_, Message> = if state.slow {
            ring::spinner(13.0, p.muted_foreground, self.moves())
        } else {
            icon(Icon::Reload, 13.0, p.muted_foreground)
        };
        let again = (!lines.is_empty()).then(|| {
            button(glyph).padding(8).style(styles::quiet(p)).on_press(refresh.clone())
        });
        let wrong = container(self.said_view(&state.wrong.text)).padding(Padding::ZERO.top(10));
        let wrong = motion::unfold(wrong, state.wrong.shown, self.moves());
        let top = row![container(field_keys(field)).width(Fill), add, container(again).id("links-refresh")]
            .spacing(6)
            .align_y(Center);
        let top = container(column![top, wrong]).padding(Padding::from([12, 14]).bottom(8));
        if lines.is_empty() {
            let reason = "Paste the link of an issue or a pull request to see its state here.";
            let nothing = self.nothing_view(Icon::Link, EMPTY.into(), reason.into(), None);
            return column![top, nothing].into();
        }
        let rows = lines.iter().map(|line| {
            (line.key(), motion::unfold(self.link_view(tab, line), line.open, self.moves()))
        });
        let failed = lines.iter().any(|line| line.error.is_some());
        let retry = row![
            text("Some could not be read.").size(12).color(p.muted_foreground),
            quiet_button(p, RETRY, Some(refresh))
        ]
        .spacing(4)
        .align_y(Center);
        let retry = container(retry).padding([6, 10]);
        let list = column![
            motion::list(rows.collect()),
            motion::unfold(retry, failed, self.moves())
        ];
        let list = scrollable(container(list).width(Fill).padding(Padding::from([0, 8]).bottom(16)))
            .style(styles::scrollbar(p))
            .height(Fill);
        column![top, list].into()
    }

    /// One of them: a click opens it on GitHub; the button over its end unlinks it.
    fn link_view<'a>(&'a self, tab: TabId, line: &'a Line) -> Element<'a, Message> {
        let p = self.palette;
        let link = &line.link;
        let one_line = |words, size: u32| text::<iced::Theme, iced::Renderer>(words).size(size)
            .wrapping(text::Wrapping::None);
        let (glyph, color, state) = match &line.item {
            Some(item) => look(p, item.state, item.pull),
            None => (
                if link.pull { Icon::PullRequest } else { Icon::Issue },
                p.muted_foreground,
                "",
            ),
        };
        let title = match &line.item {
            Some(item) => item.title.clone(),
            None if link.pull => format!("Pull request #{}", link.number),
            None => format!("#{}", link.number),
        };
        let after = match &line.error {
            Some(error) => format!(" · {}", error.lines().next().unwrap_or_default()),
            None if state.is_empty() => String::new(),
            None => format!(" · {state}"),
        };
        let words = column![
            one_line(title, 13).font(medium()).color(p.foreground),
            one_line(format!("{}{after}", link.name()), 12).color(p.muted_foreground)
        ]
        .spacing(3);
        let content = row![icon(glyph, 15.0, color), container(words).width(Fill).clip(true)]
            .spacing(11)
            .align_y(Center);
        let whole = button(content)
            .width(Fill)
            .padding([8, 10])
            .style(styles::quiet(p))
            .on_press(Message::Link(link.url()));
        let surface = styles::Surface { color: p.background, alpha: 1.0 };
        let unlink = button(icon(Icon::Close, 12.0, p.muted_foreground))
            .padding(6)
            .style(styles::row_action(p, surface))
            .on_press(Message::Links(Event::Unlink { tab, link: link.clone() }));
        let unlink = container(unlink).id("unlink");
        let unlink = container(unlink).align_right(Fill).center_y(Fill).padding(Padding::ZERO.right(10));
        iced::widget::hover(whole, unlink)
    }
}

fn read(tab: TabId, request: u64, link: GitHubLink) -> Task<Message> {
    Task::perform(linked_item(link.clone()), move |result| {
        Message::Links(Event::Item { tab, request, link: link.clone(), result })
    })
}
