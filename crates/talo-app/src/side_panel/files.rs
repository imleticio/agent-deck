//! The files of the thread's folder: a tree with a search, and the text of the one that is open, over the
//! tree or beside it if there is room.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use iced::widget::operation::{self, AbsoluteOffset};
use iced::widget::scrollable::{Direction, Scrollbar, Viewport};
use iced::widget::{button, column, container, row, rule, scrollable, space, stack, text, text_input};
use iced::{Center, Element, Fill, Padding, Task};
use talo_core::errors::AppError;
use talo_core::files::{self as disk, Content};
use talo_core::worktrees::pause;

use self::contents::{Colors, Numbered, Text};
use self::rows::{Fold, ROW, Rows, Source};
use self::tree::{Files, Found, Row};
pub use self::widgets::Key;
use self::widgets::{arrival, focus_if_free, keys};
use super::{At, TabId};
use crate::code_view::{LINE, code_view};
use crate::field_keys::field_keys;
use crate::icons::{Icon, icon};
use crate::split::{Widths, split};
use crate::{App, Message, medium, motion, off_thread, styles, theme};

mod contents;
mod rows;
mod tree;
mod widgets;

/// In the search field.
pub const SEARCH: &str = "Search files";
pub const NO_REPOSITORY: &str = "This thread has no repository";
pub const NO_MATCH: &str = "No files match";
pub const EMPTY_FOLDER: &str = "This folder is empty";
pub const EMPTY_FILE: &str = "This file is empty";
pub const BINARY: &str = "Binary file not shown";
pub const TOO_LARGE: &str = "File too large to show";
pub const GONE: &str = "This file is no longer here";
pub const NO_PERMISSION: &str = "You do not have permission to read this file";
pub const OUTSIDE: &str = "This link goes out of the folder";
pub const NOT_A_FILE: &str = "This is not a file that can be shown";
pub const RETRY: &str = "Retry";
const LOADING: &str = "Reading the files";

/// Over this width of the panel, the tree and the file are side by side.
pub const BESIDE_OVER: f32 = 760.0;
/// The width of the tree then.
const TREE: f32 = 280.0;

/// What takes less is not said to be loading.
const MOMENT: Duration = Duration::from_millis(300);
/// How long `Copied` shows.
const COPIED: Duration = Duration::from_secs(2);

/// Who has the keyboard besides the field.
const KEYS: &str = "files";
pub const FIELD: &str = "files-search";
pub const LIST: &str = "files-list";
pub const TEXT: &str = "files-text";

#[derive(Debug, Clone)]
pub enum Event {
    Listed { tab: TabId, request: u64, result: Result<Arc<Files>, Failure> },
    /// It takes more than a moment.
    Slow { tab: TabId, request: u64 },
    Retry(TabId),
    /// The field can be given the keyboard.
    Ready(TabId),
    Search(TabId, String),
    Found { tab: TabId, request: u64, search: Search },
    /// A click on a line, by its place among those that are out.
    Press(TabId, usize),
    Key(TabId, Key),
    Scrolled { tab: TabId, of: Part, offset: AbsoluteOffset, height: f32 },
    Read { tab: TabId, request: u64, result: Result<Read, Failure> },
    Colored { tab: TabId, version: u64, colors: Option<Arc<Colors>> },
    /// Back to the tree.
    Back(TabId),
    Copy(TabId, Copied),
    CopyEnded { tab: TabId, copy: u64 },
    Reveal(TabId),
    Revealed(Result<(), String>),
}

/// What is scrolled.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    Tree,
    Found,
    File,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Copied {
    Path,
    Contents,
}

#[derive(Debug, Clone)]
pub struct Failure {
    /// The folder is not there any more.
    gone: bool,
    message: String,
}

impl From<AppError> for Failure {
    fn from(error: AppError) -> Self {
        Self { gone: error.kind == disk::FOLDER_GONE, message: error.message }
    }
}

/// What a search found, in the files it looked at.
#[derive(Debug, Clone)]
pub struct Search {
    query: String,
    files: Arc<Files>,
    found: Arc<Vec<Found>>,
}

/// What reading a file gives.
#[derive(Debug, Clone)]
pub enum Read {
    /// It is as it was.
    Same,
    New { body: Body, colors: Option<Arc<Colors>> },
}

#[derive(Debug, Clone)]
pub enum Body {
    Text(Arc<Text>),
    /// Why it is not shown.
    Note(&'static str),
    /// It could not be read.
    Failed(String),
}

/// How far something is scrolled, to put it back.
#[derive(Default)]
struct Scroll {
    offset: AbsoluteOffset,
    /// The height it is seen in; 0 while it all fits.
    height: f32,
    /// It was put back then: until it is, it says that it is at the top.
    restored: Option<Instant>,
}

impl Scroll {
    fn restore(&mut self, id: &'static str) -> Task<Message> {
        if self.offset.x == 0.0 && self.offset.y == 0.0 {
            return Task::none();
        }
        self.restored = Some(Instant::now());
        operation::scroll_to(id, self.offset)
    }

    fn scrolled(&mut self, id: &'static str, offset: AbsoluteOffset, height: f32) -> Task<Message> {
        self.height = height;
        let restored = self.restored.take().is_some_and(|then| then.elapsed() < MOMENT);
        if restored && offset.x == 0.0 && offset.y == 0.0 {
            return operation::scroll_to(id, self.offset);
        }
        self.offset = offset;
        Task::none()
    }

    /// Scrolls no more than it takes to see from `top` to `end`.
    fn reach(&self, id: &'static str, top: f32, end: f32) -> Task<Message> {
        let y = match self.offset.y {
            _ if self.height == 0.0 => return Task::none(),
            y if top < y => top,
            y if end > y + self.height => end - self.height,
            _ => return Task::none(),
        };
        operation::scroll_to(id, AbsoluteOffset { x: self.offset.x, y })
    }
}

/// Tells who finds the colors of a file that nobody waits for them any more.
#[derive(Default)]
struct Stop(Arc<AtomicBool>);

impl Drop for Stop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

/// The file that is open.
struct Viewer {
    path: String,
    /// Which time a file was opened.
    number: u64,
    /// `None`: it is being read.
    body: Option<Body>,
    colors: Option<Arc<Colors>>,
    /// Changes with its text.
    version: u64,
    slow: bool,
    scroll: Scroll,
    copied: Option<(Copied, u64, Option<Instant>)>,
    stop: Stop,
}

impl Viewer {
    fn new(path: String, number: u64) -> Self {
        Self {
            path,
            number,
            body: None,
            colors: None,
            version: number,
            slow: false,
            scroll: Scroll::default(),
            copied: None,
            stop: Stop::default(),
        }
    }

    fn text(&self) -> Option<&Arc<Text>> {
        match &self.body {
            Some(Body::Text(text)) => Some(text),
            _ => None,
        }
    }
}

/// What a tab has.
#[derive(Default)]
struct Folder {
    path: Option<String>,
    files: Option<Arc<Files>>,
    /// Why they could not be listed the last time.
    failed: Option<Failure>,
    /// The last time they were asked for.
    request: u64,
    slow: bool,
    open: HashSet<String>,
    rows: Vec<Row>,
    /// Changes with the lines.
    version: u64,
    fold: Option<Fold>,
    query: String,
    /// What is shown in place of the tree.
    search: Option<(Search, u64)>,
    /// The search that is awaited, and whether Enter was pressed since: it opens the best one.
    awaited: Option<u64>,
    enters: bool,
    /// The line of the tree with the keyboard, and that of the search.
    marked: Option<String>,
    best: usize,
    tree_scroll: Scroll,
    found_scroll: Scroll,
    /// It stays while it slides away.
    viewer: Option<Viewer>,
    shown: bool,
    /// The file that is being read.
    reading: Option<(u64, String)>,
    /// The field gets the keyboard when it is seen for the first time.
    wants: bool,
    /// Something was done here since it was shown: only that is seen moving.
    moves: bool,
}

impl Folder {
    fn lay_rows(&mut self, version: u64) {
        if let Some(files) = &self.files {
            self.rows = files.rows(&self.open);
            self.version = version;
        }
    }

    /// Opens a folder, or closes it.
    fn toggle(&mut self, path: &str, number: u64) {
        let Some(at) = self.row_of(path) else {
            return;
        };
        let before = self.rows.len();
        let open = !self.open.remove(path);
        if open {
            self.open.insert(path.to_owned());
        }
        self.lay_rows(number);
        let count = before.abs_diff(self.rows.len());
        self.fold = Some(Fold { number, at, count, open });
        self.moves = true;
    }

    fn row_of(&self, path: &str) -> Option<usize> {
        let node = self.files.as_ref()?.place(path)?;
        self.rows.iter().position(|row| row.node == node)
    }

    fn list_scroll(&mut self) -> &mut Scroll {
        if self.search.is_some() { &mut self.found_scroll } else { &mut self.tree_scroll }
    }
}

#[derive(Default)]
pub(crate) struct Folders {
    tabs: HashMap<TabId, Folder>,
    last: u64,
}

impl Folders {
    /// A number that nothing had before: of a request, of a version.
    fn next(&mut self) -> u64 {
        self.last += 1;
        self.last
    }
}

/// The file that is open in a tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OpenFile<'a> {
    /// From the folder of the thread.
    pub path: &'a str,
    /// `None`: it is not text, or not read yet.
    pub text: Option<&'a str>,
    pub colored: bool,
}

async fn list(folder: String, before: Option<Arc<Files>>) -> Result<Arc<Files>, Failure> {
    let listing = disk::list(&PathBuf::from(folder)).await.map_err(|error| {
        let failure = Failure::from(error);
        let message = match failure.gone {
            true => failure.message,
            false => format!("Could not read the files: {}", failure.message),
        };
        Failure { message, ..failure }
    })?;
    let files = off_thread(move || match before {
        Some(before) if before.listing == listing => before,
        _ => Arc::new(Files::new(listing)),
    });
    let failed = || Failure { gone: false, message: "Could not read the files".into() };
    files.await.ok_or_else(failed)
}

/// Reads `path`. One that was open `before` comes with its colors: its text does not lose them for a
/// moment.
async fn read(
    folder: String,
    path: String,
    before: Option<Arc<Text>>,
    dark: bool,
    stop: Arc<AtomicBool>,
) -> Result<Read, Failure> {
    let note = |note| Ok(Read::New { body: Body::Note(note), colors: None });
    let raw = match disk::read(&PathBuf::from(folder), &path).await? {
        Content::Text(raw) => raw,
        Content::Binary => return note(BINARY),
        Content::TooLarge => return note(TOO_LARGE),
        Content::Gone => return note(GONE),
        Content::NoPermission => return note(NO_PERMISSION),
        Content::Outside => return note(OUTSIDE),
        Content::NotAFile => return note(NOT_A_FILE),
    };
    let read = off_thread(move || {
        if before.as_ref().is_some_and(|before| before.raw == raw) {
            return Read::Same;
        }
        let text = Arc::new(Text::new(raw));
        let colors = before.and_then(|_| contents::color(&text, name_of(&path), dark, &stop));
        Read::New { body: Body::Text(text), colors: colors.map(Arc::new) }
    });
    read.await.ok_or_else(|| Failure { gone: false, message: "it could not be laid out".into() })
}

fn name_of(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

fn message(event: Event) -> Message {
    Message::Files(event)
}

/// Tells that `request` takes more than a moment.
fn slow(tab: TabId, request: u64) -> Task<Message> {
    Task::perform(pause(MOMENT), move |()| message(Event::Slow { tab, request }))
}

impl App {
    fn files_of(&mut self, tab: TabId) -> Option<&mut Folder> {
        self.side.files.tabs.get_mut(&tab)
    }

    /// The file that is open in a tab of files.
    pub fn side_file(&self, tab: TabId) -> Option<OpenFile<'_>> {
        let folder = self.side.files.tabs.get(&tab).filter(|folder| folder.shown)?;
        let viewer = folder.viewer.as_ref()?;
        Some(OpenFile {
            path: &viewer.path,
            text: viewer.text().map(|text| text.raw.as_str()),
            colored: viewer.colors.is_some(),
        })
    }

    /// The width of what is under the bar, without the line at its edge.
    fn files_width(&self) -> f32 {
        (self.side_widths().panel - 1.0).max(0.0)
    }

    /// The file takes the place of the tree.
    fn files_covered(&self) -> bool {
        self.files_width() < BESIDE_OVER
    }

    pub(super) fn files_shown(&mut self, at: &At) -> Task<Message> {
        let folder = self.side.files.tabs.entry(at.tab).or_default();
        if folder.path != at.folder {
            // Opened to look for something.
            *folder = Folder { path: at.folder.clone(), wants: true, ..Folder::default() };
        }
        folder.moves = false;
        let mut tasks = Vec::new();
        if folder.files.is_some() {
            tasks.push(folder.list_scroll().restore(LIST));
        }
        if let Some(viewer) = folder.viewer.as_mut().filter(|_| folder.shown) {
            tasks.push(viewer.scroll.restore(TEXT));
        }
        tasks.push(self.files_reload(at.tab));
        Task::batch(tasks)
    }

    /// Lists the files again, and reads the one that is open. What is there stays until then.
    fn files_reload(&mut self, tab: TabId) -> Task<Message> {
        let request = self.side.files.next();
        let Some(folder) = self.files_of(tab) else {
            return Task::none();
        };
        let Some(path) = folder.path.clone() else {
            return Task::none();
        };
        folder.request = request;
        let first = folder.files.is_none() && folder.failed.is_none();
        let listed = Task::perform(list(path, folder.files.clone()), move |result| {
            message(Event::Listed { tab, request, result })
        });
        let open = folder.viewer.as_ref().filter(|_| folder.shown).map(|it| it.path.clone());
        // One that was chosen meanwhile is being read already.
        let read = match open {
            Some(open) if folder.reading.as_ref().is_none_or(|(_, path)| *path == open) => {
                self.files_read(tab, open)
            }
            _ => Task::none(),
        };
        let slow = if first { slow(tab, request) } else { Task::none() };
        Task::batch([listed, read, slow])
    }

    fn files_read(&mut self, tab: TabId, path: String) -> Task<Message> {
        let request = self.side.files.next();
        let dark = self.mode == theme::Mode::Dark;
        let Some(folder) = self.files_of(tab) else {
            return Task::none();
        };
        let Some(place) = folder.path.clone() else {
            return Task::none();
        };
        folder.reading = Some((request, path.clone()));
        let there = folder.viewer.as_ref().filter(|viewer| viewer.path == path);
        let before = there.and_then(|viewer| viewer.text().cloned());
        let stop = there.map(|viewer| viewer.stop.0.clone()).unwrap_or_default();
        let slow = if before.is_none() { slow(tab, request) } else { Task::none() };
        let read = Task::perform(read(place, path, before, dark, stop), move |result| {
            message(Event::Read { tab, request, result })
        });
        Task::batch([read, slow])
    }

    /// Shows a file: in the place of the one that is open, once it is read.
    fn files_open(&mut self, tab: TabId, path: String) -> Task<Message> {
        let covers = self.files_covered();
        let (number, version) = (self.side.files.next(), self.side.files.next());
        let Some(folder) = self.files_of(tab) else {
            return Task::none();
        };
        folder.moves = true;
        folder.marked = Some(path.clone());
        // The folders it is in, for when the search ends.
        let open = folder.open.len();
        folder.open.extend(path.match_indices('/').map(|(end, _)| path[..end].to_owned()));
        if folder.open.len() > open {
            folder.lay_rows(version);
        }
        let keyboard = if covers { operation::focus(KEYS) } else { Task::none() };
        let viewer = folder.viewer.as_ref().filter(|_| folder.shown);
        if viewer.is_some_and(|viewer| viewer.path == path) {
            folder.reading.take_if(|(_, reading)| *reading != path);
            return keyboard;
        }
        if viewer.is_none_or(|viewer| viewer.body.is_none()) {
            folder.viewer = Some(Viewer::new(path.clone(), number));
        }
        folder.shown = true;
        Task::batch([keyboard, self.files_read(tab, path)])
    }

    fn files_search(&mut self, tab: TabId) -> Task<Message> {
        let request = self.side.files.next();
        let Some(folder) = self.files_of(tab) else {
            return Task::none();
        };
        let Some(files) = folder.files.clone() else {
            return Task::none();
        };
        folder.awaited = Some(request);
        let query = folder.query.clone();
        let search = off_thread(move || {
            let found = Arc::new(files.search(&query));
            Search { query, files, found }
        });
        Task::perform(search, move |search| match search {
            Some(search) => message(Event::Found { tab, request, search }),
            None => message(Event::Slow { tab, request }),
        })
    }

    pub(crate) fn files_event(&mut self, event: Event) -> Task<Message> {
        match event {
            Event::Listed { tab, request, result } => return self.files_listed(tab, request, result),
            Event::Slow { tab, request } => {
                let number = self.side.files.next();
                let Some(folder) = self.files_of(tab) else {
                    return Task::none();
                };
                if folder.request == request {
                    folder.slow = folder.files.is_none();
                }
                if let Some((_, path)) = folder.reading.take_if(|(reading, _)| *reading == request) {
                    // The one before does not stay for longer.
                    if folder.viewer.as_ref().is_none_or(|viewer| viewer.path != path) {
                        folder.viewer = Some(Viewer::new(path.clone(), number));
                    }
                    if let Some(viewer) = &mut folder.viewer {
                        viewer.slow = true;
                    }
                    folder.reading = Some((request, path));
                }
            }
            Event::Retry(tab) => return self.files_reload(tab),
            Event::Ready(tab) => {
                let is_free = !self.has_dialog() && !self.terminal_focused();
                let wants = self.files_of(tab).is_some_and(|it| std::mem::take(&mut it.wants));
                if wants && is_free {
                    return focus_if_free(FIELD);
                }
            }
            Event::Search(tab, query) => {
                let Some(folder) = self.files_of(tab) else {
                    return Task::none();
                };
                folder.query = query;
                folder.enters = false;
                if !folder.query.trim().is_empty() {
                    return self.files_search(tab);
                }
                folder.awaited = None;
                if folder.search.take().is_some() {
                    folder.moves = true;
                    return folder.tree_scroll.restore(LIST);
                }
            }
            Event::Found { tab, request, search } => {
                let version = self.side.files.next();
                let Some(folder) = self.files_of(tab).filter(|it| it.awaited == Some(request)) else {
                    return Task::none();
                };
                folder.awaited = None;
                folder.moves = true;
                let enters = std::mem::take(&mut folder.enters);
                let before = folder.search.replace((search, version));
                let again = before.is_some_and(|(before, _)| before.query == folder.query);
                let mut to_top = Task::none();
                if !again {
                    folder.best = 0;
                    folder.found_scroll.offset = AbsoluteOffset::default();
                    to_top = operation::scroll_to(LIST, AbsoluteOffset { x: 0.0, y: 0.0 });
                }
                if enters {
                    return Task::batch([to_top, self.files_enter(tab)]);
                }
                return to_top;
            }
            Event::Press(tab, index) => return self.files_press(tab, index),
            Event::Key(tab, key) => return self.files_key(tab, key),
            Event::Scrolled { tab, of, offset, height } => {
                let Some(folder) = self.files_of(tab) else {
                    return Task::none();
                };
                return match of {
                    Part::Tree => folder.tree_scroll.scrolled(LIST, offset, height),
                    Part::Found => folder.found_scroll.scrolled(LIST, offset, height),
                    Part::File => match &mut folder.viewer {
                        Some(viewer) => viewer.scroll.scrolled(TEXT, offset, height),
                        None => Task::none(),
                    },
                };
            }
            Event::Read { tab, request, result } => return self.files_was_read(tab, request, result),
            Event::Colored { tab, version, colors } => {
                let viewer = self.files_of(tab).and_then(|folder| folder.viewer.as_mut());
                if let Some(viewer) = viewer.filter(|viewer| viewer.version == version) {
                    viewer.colors = colors;
                }
            }
            Event::Back(tab) => {
                if let Some(folder) = self.files_of(tab) {
                    folder.shown = false;
                    folder.reading = None;
                    folder.moves = true;
                }
            }
            Event::Copy(tab, what) => {
                let copy = self.side.files.next();
                let start = self.moves().then(Instant::now);
                let viewer = self.files_of(tab).and_then(|folder| folder.viewer.as_mut());
                let Some(viewer) = viewer else {
                    return Task::none();
                };
                let copied = match (what, viewer.text()) {
                    (Copied::Path, _) => viewer.path.clone(),
                    (Copied::Contents, Some(text)) => text.raw.clone(),
                    (Copied::Contents, None) => return Task::none(),
                };
                viewer.copied = Some((what, copy, start));
                let ended = Task::perform(pause(COPIED), move |()| {
                    message(Event::CopyEnded { tab, copy })
                });
                return Task::batch([iced::clipboard::write(copied), ended]);
            }
            Event::CopyEnded { tab, copy } => {
                if let Some(viewer) = self.files_of(tab).and_then(|folder| folder.viewer.as_mut()) {
                    viewer.copied.take_if(|(_, there, _)| *there == copy);
                }
            }
            Event::Reveal(tab) => {
                let Some(folder) = self.files_of(tab) else {
                    return Task::none();
                };
                if let (Some(place), Some(viewer)) = (folder.path.clone(), &folder.viewer) {
                    let path = viewer.path.clone();
                    let reveal = async move { disk::reveal(&PathBuf::from(place), &path).await };
                    return Task::perform(reveal, |result| {
                        message(Event::Revealed(result.map_err(|error| error.to_string())))
                    });
                }
            }
            Event::Revealed(result) => {
                if let Err(error) = result {
                    self.notice = Some(format!("Could not show the file in the Finder: {error}"));
                }
            }
        }
        Task::none()
    }

    fn files_listed(
        &mut self,
        tab: TabId,
        request: u64,
        result: Result<Arc<Files>, Failure>,
    ) -> Task<Message> {
        let version = self.side.files.next();
        let Some(folder) = self.files_of(tab).filter(|folder| folder.request == request) else {
            return Task::none();
        };
        folder.moves = true;
        folder.slow = false;
        let failed = folder.failed.take().is_some();
        let files = match result {
            Ok(files) => files,
            Err(failure) => {
                folder.failed = Some(failure);
                return Task::none();
            }
        };
        let mut tasks = Vec::new();
        if failed {
            // It is there anew.
            tasks.push(folder.list_scroll().restore(LIST));
        }
        let before = folder.files.replace(files.clone());
        if before.as_ref().is_some_and(|before| Arc::ptr_eq(before, &files)) {
            return Task::batch(tasks);
        }
        folder.lay_rows(version);
        if !folder.query.trim().is_empty() {
            tasks.push(self.files_search(tab));
        }
        Task::batch(tasks)
    }

    fn files_was_read(
        &mut self,
        tab: TabId,
        request: u64,
        result: Result<Read, Failure>,
    ) -> Task<Message> {
        let (number, version) = (self.side.files.next(), self.side.files.next());
        let dark = self.mode == theme::Mode::Dark;
        let Some(folder) = self.files_of(tab) else {
            return Task::none();
        };
        let Some((_, path)) = folder.reading.take_if(|(reading, _)| *reading == request) else {
            return Task::none();
        };
        folder.moves = true;
        let (body, colors) = match result {
            Ok(Read::Same) => return Task::none(),
            Ok(Read::New { body, colors }) => (body, colors),
            Err(failure) if failure.gone => {
                folder.failed = Some(failure);
                return Task::none();
            }
            Err(failure) => {
                let error = format!("Could not read the file: {}", failure.message);
                (Body::Failed(error), None)
            }
        };
        if folder.viewer.as_ref().is_none_or(|viewer| viewer.path != path) {
            folder.viewer = Some(Viewer::new(path, number));
        }
        let Some(viewer) = &mut folder.viewer else {
            return Task::none();
        };
        viewer.body = Some(body);
        viewer.colors = colors;
        viewer.version = version;
        viewer.slow = false;
        let (Some(text), None) = (viewer.text().cloned(), &viewer.colors) else {
            return Task::none();
        };
        let (path, stop) = (viewer.path.clone(), viewer.stop.0.clone());
        let color = off_thread(move || contents::color(&text, name_of(&path), dark, &stop));
        Task::perform(color, move |colors| {
            message(Event::Colored { tab, version, colors: colors.flatten().map(Arc::new) })
        })
    }

    fn files_press(&mut self, tab: TabId, index: usize) -> Task<Message> {
        let number = self.side.files.next();
        let Some(folder) = self.files_of(tab) else {
            return Task::none();
        };
        if let Some((search, _)) = &folder.search {
            let Some(found) = search.found.get(index) else {
                return Task::none();
            };
            let path = search.files.node(found.node).path.clone();
            folder.best = index;
            return self.files_open(tab, path);
        }
        let (Some(files), Some(row)) = (folder.files.clone(), folder.rows.get(index)) else {
            return Task::none();
        };
        let node = files.node(row.node);
        if node.is_folder {
            folder.marked = Some(node.path.clone());
            folder.toggle(&node.path, number);
            return Task::none();
        }
        self.files_open(tab, node.path.clone())
    }

    /// Enter on the marked line.
    fn files_enter(&mut self, tab: TabId) -> Task<Message> {
        let Some(folder) = self.files_of(tab) else {
            return Task::none();
        };
        let index = match (&folder.search, &folder.marked) {
            (Some(_), _) => Some(folder.best),
            (None, Some(marked)) => folder.row_of(marked),
            (None, None) => None,
        };
        index.map_or_else(Task::none, |index| self.files_press(tab, index))
    }

    fn files_key(&mut self, tab: TabId, key: Key) -> Task<Message> {
        let covers = self.files_covered();
        let number = self.side.files.next();
        let Some(folder) = self.files_of(tab) else {
            return Task::none();
        };
        if let Some(viewer) = folder.viewer.as_ref().filter(|_| covers && folder.shown) {
            let to = |y| operation::scroll_by(TEXT, AbsoluteOffset { x: 0.0, y });
            let page = viewer.scroll.height;
            let end = AbsoluteOffset { x: viewer.scroll.offset.x, y: f32::MAX };
            return match key {
                Key::Up => to(-3.0 * LINE),
                Key::Down => to(3.0 * LINE),
                Key::Home => operation::scroll_to(TEXT, AbsoluteOffset { y: 0.0, ..end }),
                Key::End if page > 0.0 => operation::scroll_to(TEXT, end),
                Key::Left | Key::Escape => self.files_event(Event::Back(tab)),
                Key::Right | Key::Enter | Key::End => Task::none(),
            };
        }
        if let Some((search, _)) = &folder.search {
            let last = search.found.len().saturating_sub(1);
            folder.best = match key {
                Key::Up => folder.best.saturating_sub(1),
                Key::Down => (folder.best + 1).min(last),
                Key::Home => 0,
                Key::End => last,
                Key::Escape => return self.files_event(Event::Search(tab, String::new())),
                Key::Enter if folder.awaited.is_some() => {
                    folder.enters = true;
                    return Task::none();
                }
                Key::Enter => return self.files_enter(tab),
                Key::Left | Key::Right => return Task::none(),
            };
            let top = folder.best as f32 * ROW;
            return folder.found_scroll.reach(LIST, top, top + ROW);
        }
        if key == Key::Escape {
            return self.files_event(Event::Search(tab, String::new()));
        }
        if key == Key::Enter {
            // The first search is on its way.
            folder.enters = folder.awaited.is_some();
            return if folder.enters { Task::none() } else { self.files_enter(tab) };
        }
        let Some(files) = folder.files.clone().filter(|files| !files.is_empty()) else {
            return Task::none();
        };
        let at = folder.marked.as_ref().and_then(|marked| folder.row_of(marked));
        let last = folder.rows.len() - 1;
        let row = at.map(|at| folder.rows[at]);
        let to = match (key, at, row) {
            (Key::Home, ..) | (_, None, _) => 0,
            (Key::End, ..) => last,
            (Key::Up, Some(at), _) => at.saturating_sub(1),
            (Key::Down, Some(at), _) => (at + 1).min(last),
            (Key::Left | Key::Right, Some(at), Some(row)) => {
                let node = files.node(row.node);
                if node.is_folder && row.open == (key == Key::Left) {
                    folder.toggle(&node.path, number);
                    return Task::none();
                }
                match (key, node.parent) {
                    // Into it, or out to the folder it is in.
                    (Key::Right, _) if node.is_folder => (at + 1).min(last),
                    (Key::Left, Some(parent)) => {
                        folder.rows.iter().position(|row| row.node == parent).unwrap_or(at)
                    }
                    _ => at,
                }
            }
            (_, Some(at), _) => at,
        };
        folder.marked = Some(files.node(folder.rows[to].node).path.clone());
        let top = to as f32 * ROW;
        folder.tree_scroll.reach(LIST, top, top + ROW)
    }

    pub(super) fn files_closed(&mut self, tab: TabId) {
        self.side.files.tabs.remove(&tab);
    }

    pub(super) fn files_title(&self, tab: TabId) -> Option<String> {
        self.side_file(tab).map(|file| name_of(file.path).to_owned())
    }

    pub(super) fn files_view(&self, at: &At) -> Element<'_, Message> {
        let p = self.palette;
        let Some(folder) = self.side.files.tabs.get(&at.tab) else {
            return space().into();
        };
        let tab = at.tab;
        let moves = self.moves() && !self.side.is_dragged() && (folder.moves || self.side.moves);
        let (scene, view) = match (&folder.path, &folder.failed) {
            (None, _) => (0, self.files_note(NO_REPOSITORY, None)),
            (_, Some(failure)) => (1, self.files_note(&failure.message, Some(tab))),
            _ => (2, self.files_sides(tab, folder, moves)),
        };
        arrival(view, (tab, scene), p.background, moves)
    }

    /// Something said in the place of what is not there.
    fn files_note<'a>(&self, note: &'a str, retry: Option<TabId>) -> Element<'a, Message> {
        let p = self.palette;
        let retry = retry.map(|tab| {
            button(text(RETRY).size(12))
                .padding([4, 10])
                .style(styles::outline(p))
                .on_press(message(Event::Retry(tab)))
        });
        let note = text(note).size(13).color(p.muted_foreground).align_x(Center);
        container(column![note, retry].spacing(12).align_x(Center)).center(Fill).padding(24).into()
    }

    fn files_wait(&self) -> Element<'_, Message> {
        let color = self.palette.muted_foreground;
        let words = text(LOADING).size(13).color(color);
        let dots = motion::dots(color, 16.0, self.moves());
        container(row![words, dots].spacing(8).align_y(Center)).center(Fill).into()
    }

    /// The tree and the file: one over the other, or side by side.
    fn files_sides<'a>(&'a self, tab: TabId, folder: &'a Folder, moves: bool) -> Element<'a, Message> {
        let p = self.palette;
        let (width, covers) = (self.files_width(), self.files_covered());
        let room = if covers { width } else { width - TREE };
        let widths = match folder.shown {
            true => Widths { panel: room, beside: if covers { 0.0 } else { room } },
            false => Widths { panel: 0.0, beside: 0.0 },
        };
        let file = folder.viewer.as_ref().map(|viewer| self.files_file(tab, viewer, room, moves));
        let edge = (!covers).then(|| {
            rule::vertical(1).style(styles::divider(styles::over(p.background, p.border)))
        });
        let file = container(row![edge, file]).width(Fill).height(Fill).style(styles::pane(p));
        // As it begins to slide it is not laid out yet: a container does not stand that.
        let file = stack![file];
        let sides = split(self.files_tree(tab, folder, moves), file, widths, moves);
        let escapes = !folder.query.is_empty() || folder.shown && covers;
        let ready = folder.wants.then(|| message(Event::Ready(tab)));
        keys(sides, KEYS, FIELD, escapes, move |key| message(Event::Key(tab, key)), ready)
    }

    fn files_tree<'a>(&'a self, tab: TabId, folder: &'a Folder, moves: bool) -> Element<'a, Message> {
        let p = self.palette;
        let field = text_input(SEARCH, &folder.query)
            .id(FIELD)
            .size(13)
            .padding([7, 0])
            .style(styles::bare_field(p))
            .on_input(move |query| message(Event::Search(tab, query)));
        let clear = (!folder.query.is_empty()).then(|| {
            button(icon(Icon::Close, 12.0, p.muted_foreground))
                .padding(3)
                .style(styles::ghost(p))
                .on_press(message(Event::Search(tab, String::new())))
        });
        let field = row![icon(Icon::Search, 13.0, p.muted_foreground), field_keys(field), clear]
            .spacing(8)
            .align_y(Center);
        let field = container(field).padding([0, 10]).style(styles::search_box(p));
        let (scene, list) = match (&folder.files, &folder.search) {
            (None, _) if folder.slow => (0, self.files_wait()),
            (None, _) => (1, space().into()),
            (Some(files), _) if files.is_empty() => (2, self.files_note(EMPTY_FOLDER, None)),
            (_, Some((search, _))) if search.found.is_empty() => (3, self.files_note(NO_MATCH, None)),
            (_, Some((search, version))) => {
                let best = search.found.get(folder.best).map(|found| found.node);
                let source = Source::Found { files: &search.files, found: &search.found };
                (4, self.files_lines(tab, folder, source, *version, best, moves))
            }
            (Some(files), None) => {
                let marked = folder.marked.as_ref().and_then(|marked| files.place(marked));
                let source = Source::Tree { files, rows: &folder.rows };
                (5, self.files_lines(tab, folder, source, folder.version, marked, moves))
            }
        };
        let cut = folder.files.as_ref().filter(|files| files.listing.cut).map(|files| {
            let note = format!("Only {} files are shown", files.listing.files.len());
            container(text(note).size(11).color(p.muted_foreground)).padding([6, 16])
        });
        let list = arrival(list, (tab, scene), p.background, moves);
        let list = container(list).width(Fill).height(Fill);
        column![container(field).padding(Padding::from([8, 8])), list, cut].into()
    }

    fn files_lines<'a>(
        &'a self,
        tab: TabId,
        folder: &'a Folder,
        source: Source<'a>,
        version: u64,
        marked: Option<u32>,
        moves: bool,
    ) -> Element<'a, Message> {
        let p = self.palette;
        let (files, of) = match &source {
            Source::Tree { files, .. } => (*files, Part::Tree),
            Source::Found { files, .. } => (*files, Part::Found),
        };
        let open = folder.viewer.as_ref().filter(|_| folder.shown);
        let open = folder.reading.as_ref().map(|(_, path)| path).or(open.map(|open| &open.path));
        let rows = Rows {
            palette: p,
            source,
            version,
            fold: folder.fold.filter(|_| of == Part::Tree),
            moves,
            marked,
            chosen: open.and_then(|open| files.place(open)),
            on_press: Box::new(move |index| message(Event::Press(tab, index))),
        };
        scrollable(rows)
            .id(LIST)
            .width(Fill)
            .height(Fill)
            .style(styles::scrollbar(p))
            .on_scroll(move |seen| scrolled(tab, of, seen))
            .into()
    }

    /// The open file in `width`: its path with what can be done with it, and its text.
    fn files_file<'a>(
        &'a self,
        tab: TabId,
        viewer: &'a Viewer,
        width: f32,
        moves: bool,
    ) -> Element<'a, Message> {
        let p = self.palette;
        let copy = |what, id, name| {
            let copied = viewer.copied.filter(|(copied, ..)| *copied == what);
            let (kind, name) = match (copied, what) {
                (Some(_), _) => (Icon::Check, "Copied"),
                (_, Copied::Path) => (Icon::Link, name),
                (_, Copied::Contents) => (Icon::Copy, name),
            };
            let can = what == Copied::Path || viewer.text().is_some();
            let press = can.then(|| message(Event::Copy(tab, what)));
            let start = copied.and_then(|(.., start)| start);
            motion::pop(self.bar_button(id, kind, name, false, press), start)
        };
        let back = |id, kind, name| {
            self.bar_button(id, kind, name, false, Some(message(Event::Back(tab))))
        };
        let covers = self.files_covered();
        let start = covers.then(|| back("file-back", Icon::ArrowLeft, "Back to the files (esc)"));
        let end = (!covers).then(|| back("file-close", Icon::Close, "Close the file"));
        let reveal = Some(message(Event::Reveal(tab)));
        let tools = row![
            copy(Copied::Path, "file-copy-path", "Copy path"),
            copy(Copied::Contents, "file-copy", "Copy contents"),
            self.bar_button("file-reveal", Icon::FolderOpen, "Reveal in Finder", false, reveal),
            end
        ]
        .spacing(2);
        let (inside, name) = heading(&viewer.path, ((width - 4.0 * 34.0 - 48.0) / 7.0) as usize);
        let path = row![
            text(inside).size(13).color(p.muted_foreground).wrapping(text::Wrapping::None),
            text(name).size(13).font(medium()).wrapping(text::Wrapping::None)
        ];
        let left = if covers { 8.0 } else { 14.0 };
        let heading = row![start, container(path).width(Fill).clip(true), tools]
            .spacing(6)
            .height(40)
            .align_y(Center)
            .padding(Padding { left, ..Padding::from([0, 8]) });
        let line = rule::horizontal(1).style(styles::divider(styles::over(p.background, p.border)));
        let (scene, body) = match &viewer.body {
            None if viewer.slow => (1, self.files_wait()),
            None => (0, space().into()),
            Some(Body::Note(note)) => (2, self.files_note(note, None)),
            Some(Body::Failed(error)) => (3, self.files_note(error, Some(tab))),
            Some(Body::Text(it)) if it.is_empty() => (4, self.files_note(EMPTY_FILE, None)),
            Some(Body::Text(it)) => (5, self.files_code(tab, viewer, it)),
        };
        // From one of these to another there is nothing to scroll, but in the last one.
        let body = arrival(body, (viewer.number, scene), p.background, moves);
        column![heading, line, container(body).width(Fill).height(Fill)].width(Fill).into()
    }

    fn files_code<'a>(&'a self, tab: TabId, viewer: &'a Viewer, text: &Arc<Text>) -> Element<'a, Message> {
        let p = self.palette;
        let lines = Numbered {
            text: text.clone(),
            colors: viewer.colors.clone(),
            plain: styles::mix(p.background, p.foreground, 0.88),
            version: viewer.version,
        };
        let muted = styles::mix(p.background, p.muted_foreground, 0.6);
        let bar = || Scrollbar::new().width(8).scroller_width(6);
        scrollable(code_view(lines, muted, p.background, None))
            .id(TEXT)
            .direction(Direction::Both { vertical: bar(), horizontal: bar() })
            .width(Fill)
            .height(Fill)
            .style(styles::scrollbar(p))
            .on_scroll(move |seen| scrolled(tab, Part::File, seen))
            .into()
    }
}

fn scrolled(tab: TabId, of: Part, seen: Viewport) -> Message {
    let height = seen.bounds().height;
    message(Event::Scrolled { tab, of, offset: seen.absolute_offset(), height })
}

/// The folder of `path` with its last `/`, and its name, in `room` characters: the folder loses its
/// start before the name loses its end.
fn heading(path: &str, room: usize) -> (String, String) {
    let name = name_of(path);
    let folder = &path[..path.len() - name.len()];
    let left = room.saturating_sub(name.chars().count());
    let letters = folder.chars().count();
    let folder = match letters {
        _ if letters <= left => folder.to_owned(),
        _ if left < 4 => String::new(),
        _ => format!("…{}", folder.chars().skip(letters + 1 - left).collect::<String>()),
    };
    (folder, crate::truncate(name, room.max(8)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn s5_the_heading_keeps_the_name_and_the_nearest_folders() {
        let cut = |room| {
            let (folder, name) = heading("crates/talo-app/src/main.rs", room);
            format!("{folder}{name}")
        };
        assert_eq!(cut(40), "crates/talo-app/src/main.rs");
        assert_eq!(cut(17), "…-app/src/main.rs");
        assert_eq!(cut(9), "main.rs");
        assert_eq!(cut(0), "main.rs");
    }
}
