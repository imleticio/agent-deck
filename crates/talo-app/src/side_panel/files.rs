//! The files of the thread's folder: a tree with a search, and the text of the one that is open, that can be
//! changed, over the tree or beside it if there is room.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use iced::widget::operation::{self, AbsoluteOffset};
use iced::widget::scrollable::Viewport;
use iced::widget::{button, column, container, row, rule, scrollable, space, stack, text, text_input};
use iced::{Center, Element, Fill, Padding, Task};
use talo_core::errors::AppError;
use talo_core::files::{self as disk, Content, Written};
use talo_core::worktrees::pause;

pub use self::code::{Edit, Place};
use self::code::{Code, Reach};
use self::contents::{Colors, Text};
pub use self::contents::{LONG_LINES, NOT_UTF8};
pub use self::editor::Act;
use self::editor::Editor;
use self::rows::{Fold, ROW, Rows, Source};
use self::tree::{Files, Found, Row};
pub use self::widgets::Key;
use self::widgets::{arrival, focus_if_free, keys};
use super::{At, TabId};
use crate::code_view::LINE;
use crate::field_keys::field_keys;
use crate::file_icons::file_icon;
use crate::icons::{Icon, icon};
use crate::split::{Widths, split};
use crate::{App, Message, medium, motion, off_thread, styles, theme};

mod code;
mod contents;
mod editor;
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
pub const SAVE: &str = "Save";
pub const DISCARD: &str = "Discard";
/// The file was written by someone else, and here it has changes that are not saved.
pub const CHANGED: &str = "This file changed on disk";
pub const RELOAD: &str = "Reload";
pub const OVERWRITE: &str = "Overwrite";
/// Over the files with changes that are not saved and that are not in the folder.
pub const ONLY_HERE: &str = "Not saved, and no longer in the folder";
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
/// The text itself, inside what is scrolled.
pub const CODE: &str = "files-code";

/// After this long without a change, the colors are found again.
const PAINT: Duration = Duration::from_millis(120);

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
    /// Opens a file that is only here.
    Open(TabId, String),
    /// A click on a line, by its place among those that are out.
    Press(TabId, usize),
    Key(TabId, Key),
    Scrolled { tab: TabId, of: Part, offset: AbsoluteOffset, height: f32 },
    Read { tab: TabId, request: u64, result: Result<Read, Failure> },
    /// Something in the text of the open file.
    Act(TabId, Act),
    /// Nothing changed in it for a moment.
    Paint { tab: TabId, version: u64 },
    Colored { tab: TabId, version: u64, colors: Option<Arc<Colors>> },
    Save(TabId),
    /// Back to what is on disk.
    Discard(TabId),
    /// What is here goes over what is on disk.
    Overwrite(TabId),
    /// The file that was opened as `number` was written, or not.
    Saved { number: u64, text: String, result: Result<Written, String> },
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
    Text(Arc<Text>, Code),
    /// Why it is not shown.
    Note(&'static str),
    /// It could not be read.
    Failed(String),
}

impl Body {
    /// Slow if it is long.
    fn of(raw: String) -> Self {
        let text = Text::new(raw);
        let code = match text.is_fixed() {
            Some(_) => Code::new(&contents::cut(&text.raw)),
            None => Code::new(&text.raw),
        };
        Self::Text(Arc::new(text), code)
    }
}

/// Why what is here is not what is on disk, besides being changed here.
enum Clash {
    /// It says this there.
    Changed(String),
    /// It is not there, or it can not be shown any more.
    Gone(&'static str),
    /// It could not be written.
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
    /// Changes with its colors.
    shade: u64,
    /// Why it can only be read.
    fixed: Option<&'static str>,
    /// It has changes that are not on disk.
    unsaved: bool,
    /// Since when, if that was seen.
    since: Option<Option<Instant>>,
    clash: Option<Clash>,
    /// It is being written, and whether it has to be again.
    saving: bool,
    again: bool,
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
            shade: number,
            fixed: None,
            unsaved: false,
            since: None,
            clash: None,
            saving: false,
            again: false,
            slow: false,
            scroll: Scroll::default(),
            copied: None,
            stop: Stop::default(),
        }
    }

    fn text(&self) -> Option<&Arc<Text>> {
        match &self.body {
            Some(Body::Text(text, _)) => Some(text),
            _ => None,
        }
    }

    fn code(&mut self) -> Option<&mut Code> {
        match &mut self.body {
            Some(Body::Text(_, code)) => Some(code),
            _ => None,
        }
    }

    /// What is on disk is `raw`; what is here stays.
    fn is_on_disk(&mut self, raw: String) {
        if let Some(Body::Text(text, code)) = &mut self.body {
            self.unsaved = !code.is(&raw);
            *text = Arc::new(Text::new(raw));
        }
    }

    /// Changes the text; whether it did.
    fn change(&mut self, change: impl FnOnce(&mut Code) -> Option<code::Change>) -> bool {
        let Some(Body::Text(text, code)) = &mut self.body else {
            return false;
        };
        let Some(change) = change(code) else {
            return false;
        };
        self.unsaved = !code.is(&text.raw);
        self.shade = code.version();
        // Those on their way are of another text.
        self.stop = Stop::default();
        if let Some(colors) = &mut self.colors {
            Arc::make_mut(colors).follow(change);
        }
        true
    }

    /// What it has comes from `before`, that was in its place.
    fn follow(&mut self, before: &mut Self) {
        if let (Some(Body::Text(_, code)), Some(there)) = (&mut self.body, before.code()) {
            *code = code.clone().at(there);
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
    /// The files that are not open any more and have changes that are not saved, each with its folder.
    /// They are as they were when they are opened again, in any thread.
    aside: Vec<(String, Viewer)>,
    last: u64,
}

impl Folders {
    /// A number that nothing had before: of a request, of a version.
    fn next(&mut self) -> u64 {
        self.last += 1;
        self.last
    }

    /// Something else takes the place of the file that is open in a tab.
    fn keep_aside(&mut self, tab: TabId) {
        let Some(folder) = self.tabs.get_mut(&tab) else {
            return;
        };
        let viewer = folder.viewer.take().filter(|viewer| viewer.unsaved || viewer.saving);
        if let (Some(place), Some(viewer)) = (&folder.path, viewer) {
            self.aside.push((place.clone(), viewer));
        }
    }

    /// The changes that a file has and are not saved, if it is not in `tab` where they are.
    fn take(&mut self, tab: TabId, place: &str, path: &str) -> Option<Viewer> {
        let is_it = |viewer: &Viewer| viewer.path == path;
        if let Some(at) = self.aside.iter().rposition(|(there, it)| there == place && is_it(it)) {
            return Some(self.aside.remove(at).1);
        }
        let mut others = self.tabs.iter_mut().filter(|(other, _)| **other != tab);
        others.find_map(|(_, folder)| {
            let is_there = folder.path.as_deref() == Some(place);
            let viewer = folder.viewer.take_if(|it| is_there && it.unsaved && is_it(it))?;
            folder.shown = false;
            Some(viewer)
        })
    }

    fn viewers(&self) -> impl Iterator<Item = (&str, &Viewer)> {
        let open = self.tabs.values();
        let open = open.filter_map(|it| Some((it.path.as_deref()?, it.viewer.as_ref()?)));
        open.chain(self.aside.iter().map(|(place, viewer)| (place.as_str(), viewer)))
    }

    fn viewer(&mut self, number: u64) -> Option<(&str, &mut Viewer)> {
        let open = self.tabs.values_mut();
        let open = open.filter_map(|it| Some((it.path.as_deref()?, it.viewer.as_mut()?)));
        let aside = self.aside.iter_mut().map(|(place, viewer)| (place.as_str(), viewer));
        open.chain(aside).find(|(_, viewer)| viewer.number == number)
    }

    /// The files with changes that are not saved, by the number of each one and its path.
    pub(crate) fn unsaved(&self) -> Vec<(u64, &str)> {
        let viewers = self.viewers().filter(|(_, viewer)| viewer.unsaved || viewer.saving);
        viewers.map(|(_, viewer)| (viewer.number, viewer.path.as_str())).collect()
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
    /// It has changes that are not on disk.
    pub unsaved: bool,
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
    let raw = match disk::read(&PathBuf::from(folder), &path).await? {
        Content::Text(raw) => raw,
        other => return Ok(Read::New { body: Body::Note(note_of(&other)), colors: None }),
    };
    let read = off_thread(move || {
        if before.as_ref().is_some_and(|before| before.raw == raw) {
            return Read::Same;
        }
        let body = Body::of(raw);
        let colors = match &body {
            Body::Text(_, code) if before.is_some() => {
                contents::color(code.lines(), name_of(&path), dark, &stop)
            }
            _ => None,
        };
        Read::New { body, colors: colors.map(Arc::new) }
    });
    read.await.ok_or_else(|| Failure { gone: false, message: "it could not be laid out".into() })
}

/// Why it is not shown.
fn note_of(content: &Content) -> &'static str {
    match content {
        Content::Text(_) => CHANGED,
        Content::Binary => BINARY,
        Content::TooLarge => TOO_LARGE,
        Content::Gone => GONE,
        Content::NoPermission => NO_PERMISSION,
        Content::Outside => OUTSIDE,
        Content::NotAFile => NOT_A_FILE,
    }
}

pub(super) fn name_of(path: &str) -> &str {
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
            unsaved: viewer.unsaved,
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
        let there = self.side.files.tabs.get(&at.tab);
        if there.is_some_and(|there| there.path != at.folder) {
            self.side.files.keep_aside(at.tab);
        }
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
        let place = folder.path.clone().unwrap_or_default();
        let has_it = folder.viewer.as_ref().is_some_and(|it| it.path == path && it.body.is_some());
        let is_free = viewer.is_none_or(|viewer| viewer.body.is_none());
        let aside = if has_it { None } else { self.side.files.take(tab, &place, &path) };
        if aside.is_some() || is_free && !has_it {
            self.side.files.keep_aside(tab);
        }
        let Some(folder) = self.files_of(tab) else {
            return Task::none();
        };
        let viewer = folder.viewer.take().or(aside);
        folder.viewer = viewer.or_else(|| Some(Viewer::new(path.clone(), number)));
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
                let Some(folder) = self.files_of(tab) else {
                    return Task::none();
                };
                if folder.request == request {
                    folder.slow = folder.files.is_none();
                }
                let reading = folder.reading.as_ref().filter(|(reading, _)| *reading == request);
                if let Some((_, path)) = reading.cloned() {
                    // The one before does not stay for longer.
                    if let Some(viewer) = self.files_viewer(tab, &path) {
                        viewer.slow = true;
                    }
                }
            }
            Event::Retry(tab) => return self.files_reload(tab),
            Event::Open(tab, path) => return self.files_open(tab, path),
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
                let shade = self.side.files.next();
                let viewer = self.files_of(tab).and_then(|folder| folder.viewer.as_mut());
                let Some(viewer) = viewer else {
                    return Task::none();
                };
                if colors.is_some() && viewer.code().is_some_and(|code| code.version() == version) {
                    viewer.colors = colors;
                    viewer.shade = shade;
                }
            }
            Event::Paint { tab, version } => return self.files_paint(tab, version),
            Event::Act(tab, act) => return self.files_act(tab, act),
            Event::Save(tab) => {
                let viewer = self.files_of(tab).and_then(|folder| folder.viewer.as_ref());
                if let Some(number) = viewer.map(|viewer| viewer.number) {
                    return self.files_save(number);
                }
            }
            Event::Discard(tab) => return self.files_discard(tab),
            Event::Overwrite(tab) => {
                let viewer = self.files_of(tab).and_then(|folder| folder.viewer.as_mut());
                let Some(viewer) = viewer else {
                    return Task::none();
                };
                if let Some(Clash::Changed(raw)) = viewer.clash.take_if(|it| matches!(it, Clash::Changed(_)))
                {
                    let number = viewer.number;
                    viewer.is_on_disk(raw);
                    return self.files_save(number);
                }
            }
            Event::Saved { number, text, result } => return self.files_saved(number, text, result),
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
                let copied = match (what, &viewer.body) {
                    (Copied::Path, _) => viewer.path.clone(),
                    (Copied::Contents, Some(Body::Text(_, code))) if viewer.unsaved => code.raw(),
                    (Copied::Contents, Some(Body::Text(text, _))) => text.raw.clone(),
                    (Copied::Contents, _) => return Task::none(),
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
        let shade = self.side.files.next();
        let Some(folder) = self.files_of(tab) else {
            return Task::none();
        };
        let Some((_, path)) = folder.reading.take_if(|(reading, _)| *reading == request) else {
            return Task::none();
        };
        folder.moves = true;
        let there = folder.viewer.as_mut().filter(|viewer| viewer.path == path);
        // What was read may be from before it was written.
        let is_saving = there.as_ref().is_some_and(|viewer| viewer.saving);
        let (body, colors) = match result {
            _ if is_saving => return Task::none(),
            Ok(Read::Same) => {
                if let Some(viewer) = there {
                    viewer.clash.take_if(|clash| !matches!(clash, Clash::Failed(_)));
                }
                return Task::none();
            }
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
        // What is not saved stays, whatever is on disk.
        if let Some(viewer) = there.filter(|viewer| viewer.unsaved) {
            viewer.clash = match body {
                Body::Text(text, _) if viewer.code().is_some_and(|code| code.is(&text.raw)) => {
                    viewer.is_on_disk(text.raw.clone());
                    None
                }
                Body::Text(text, _) => Some(Clash::Changed(text.raw.clone())),
                Body::Note(note) => Some(Clash::Gone(note)),
                Body::Failed(error) => Some(Clash::Failed(error)),
            };
            return Task::none();
        }
        let Some(viewer) = self.files_viewer(tab, &path) else {
            return Task::none();
        };
        let mut now = Viewer::new(path, viewer.number);
        now.body = Some(body);
        now.fixed = now.text().and_then(|text| text.is_fixed());
        now.follow(viewer);
        viewer.body = now.body;
        viewer.fixed = now.fixed;
        viewer.colors = colors;
        viewer.shade = shade;
        viewer.slow = false;
        viewer.clash = None;
        match (viewer.colors.is_some(), viewer.code().map(|code| code.version())) {
            (false, Some(version)) => self.files_paint(tab, version),
            _ => Task::none(),
        }
    }

    /// The file `path` in a tab, in the place of another one if it was there.
    fn files_viewer(&mut self, tab: TabId, path: &str) -> Option<&mut Viewer> {
        let number = self.side.files.next();
        let there = self.files_of(tab)?.viewer.as_ref();
        if there.is_none_or(|viewer| viewer.path != path) {
            self.side.files.keep_aside(tab);
            self.files_of(tab)?.viewer = Some(Viewer::new(path.to_owned(), number));
        }
        self.files_of(tab)?.viewer.as_mut()
    }

    /// Finds the colors of the open file, if it is still `version`.
    fn files_paint(&mut self, tab: TabId, version: u64) -> Task<Message> {
        let dark = self.mode == theme::Mode::Dark;
        let viewer = self.files_of(tab).and_then(|folder| folder.viewer.as_mut());
        let Some(viewer) = viewer else {
            return Task::none();
        };
        let (path, stop) = (viewer.path.clone(), viewer.stop.0.clone());
        let Some(code) = viewer.code().filter(|code| code.version() == version) else {
            return Task::none();
        };
        let lines = code.lines().to_vec();
        let color = off_thread(move || contents::color(&lines, name_of(&path), dark, &stop));
        Task::perform(color, move |colors| {
            message(Event::Colored { tab, version, colors: colors.flatten().map(Arc::new) })
        })
    }

    /// What follows a change in the text of the open file.
    fn files_changed(&mut self, tab: TabId) -> Task<Message> {
        let start = self.moves().then(Instant::now);
        let Some(folder) = self.files_of(tab) else {
            return Task::none();
        };
        folder.moves = true;
        let Some(viewer) = &mut folder.viewer else {
            return Task::none();
        };
        if !viewer.unsaved {
            viewer.since = None;
        } else if viewer.since.is_none() {
            viewer.since = Some(start);
        }
        let Some(version) = viewer.code().map(|code| code.version()) else {
            return Task::none();
        };
        Task::perform(pause(PAINT), move |()| message(Event::Paint { tab, version }))
    }

    fn files_act(&mut self, tab: TabId, act: Act) -> Task<Message> {
        let viewer = self.files_of(tab).and_then(|folder| folder.viewer.as_mut());
        let Some(viewer) = viewer else {
            return Task::none();
        };
        match act {
            Act::Edit(edit) => {
                let moves = matches!(
                    edit,
                    Edit::Left { .. } | Edit::Right { .. } | Edit::To { .. } | Edit::Word(_)
                        | Edit::Line(_) | Edit::All
                );
                if (moves || viewer.fixed.is_none()) && viewer.change(|code| code.edit(edit)) {
                    return self.files_changed(tab);
                }
            }
            Act::Copy { cut } => {
                let Some(copied) = viewer.code().and_then(|code| code.copied()) else {
                    return Task::none();
                };
                let copy = iced::clipboard::write(copied);
                let cut = cut && viewer.fixed.is_none();
                if cut && viewer.change(|code| code.edit(Edit::Backspace(Reach::Letter))) {
                    return Task::batch([copy, self.files_changed(tab)]);
                }
                return copy;
            }
            Act::Save => return self.files_event(Event::Save(tab)),
            Act::Scroll(y) => return operation::scroll_by(TEXT, AbsoluteOffset { x: 0.0, y }),
            Act::Leave => return operation::focus(KEYS),
        }
        Task::none()
    }

    /// Writes the changes of the file that was opened as `number`.
    fn files_save(&mut self, number: u64) -> Task<Message> {
        let Some((place, viewer)) = self.side.files.viewer(number) else {
            return Task::none();
        };
        if viewer.saving {
            viewer.again = true;
            return Task::none();
        }
        let (true, Some(Body::Text(before, code))) = (viewer.unsaved, &viewer.body) else {
            return Task::none();
        };
        let (place, path) = (PathBuf::from(place), viewer.path.clone());
        let (before, text) = (before.clone(), code.raw());
        viewer.saving = true;
        viewer.clash = None;
        let written = text.clone();
        let write = async move { disk::write(&place, &path, &before.raw, &text).await };
        Task::perform(write, move |result| {
            let result = result.map_err(|error| error.message);
            message(Event::Saved { number, text: written.clone(), result })
        })
    }

    fn files_saved(
        &mut self,
        number: u64,
        text: String,
        result: Result<Written, String>,
    ) -> Task<Message> {
        for folder in self.side.files.tabs.values_mut() {
            if let Some(viewer) = folder.viewer.as_ref().filter(|it| it.number == number) {
                folder.moves = true;
                // It may be from before.
                folder.reading.take_if(|(_, path)| *path == viewer.path);
            }
        }
        let Some((_, viewer)) = self.side.files.viewer(number) else {
            return Task::none();
        };
        viewer.saving = false;
        let again = std::mem::take(&mut viewer.again);
        match result {
            Ok(Written::Done) => {
                viewer.is_on_disk(text);
                if !viewer.unsaved {
                    viewer.since = None;
                } else if again {
                    return self.files_save(number);
                }
            }
            Ok(Written::Changed(there)) => {
                viewer.clash = Some(match there {
                    Content::Text(raw) => Clash::Changed(raw),
                    other => Clash::Gone(note_of(&other)),
                });
            }
            Err(error) => viewer.clash = Some(Clash::Failed(format!("Could not save: {error}"))),
        }
        let failed = viewer.clash.is_some().then(|| viewer.path.clone());
        self.side.files.aside.retain(|(_, viewer)| viewer.unsaved || viewer.saving);
        self.files_closing(failed)
    }

    /// Saves every file with changes, to close the app.
    pub(crate) fn files_save_all(&mut self) -> Task<Message> {
        let numbers: Vec<_> = self.side.files.unsaved().iter().map(|(number, _)| *number).collect();
        Task::batch(numbers.into_iter().map(|number| self.files_save(number)))
    }

    /// Leaves the open file as it is on disk: it can be undone, as anything written in it.
    fn files_discard(&mut self, tab: TabId) -> Task<Message> {
        let viewer = self.files_of(tab).and_then(|folder| folder.viewer.as_mut());
        let Some(viewer) = viewer.filter(|viewer| !viewer.saving) else {
            return Task::none();
        };
        match viewer.clash.take() {
            Some(Clash::Changed(raw)) => viewer.is_on_disk(raw),
            Some(Clash::Gone(note)) => {
                viewer.body = Some(Body::Note(note));
                viewer.unsaved = false;
                viewer.since = None;
                return Task::none();
            }
            _ => {}
        }
        let Some(text) = viewer.text().cloned() else {
            return Task::none();
        };
        viewer.fixed = text.is_fixed();
        if viewer.fixed.is_some() {
            viewer.body = Some(Body::of(text.raw.clone()));
            viewer.unsaved = false;
        } else {
            viewer.change(|code| code.put(&text.raw));
        }
        self.files_changed(tab)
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
        self.side.files.keep_aside(tab);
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
            // What is not saved is seen even so.
            (_, Some(failure)) if !(folder.shown && folder.viewer.as_ref().is_some_and(|it| it.unsaved)) => {
                let note = self.files_note(&failure.message, Some(tab));
                (1, column![self.files_only_here(tab, folder, moves), note].into())
            }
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
        keys(sides, KEYS, [FIELD, CODE], escapes, move |key| message(Event::Key(tab, key)), ready)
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
        let only_here = self.files_only_here(tab, folder, moves);
        column![container(field).padding(Padding::from([8, 8])), only_here, list, cut].into()
    }

    /// The files with changes that are not saved and that the tree does not have: this is the way to them.
    fn files_only_here<'a>(&'a self, tab: TabId, folder: &'a Folder, moves: bool) -> Element<'a, Message> {
        let p = self.palette;
        let files = folder.files.as_ref().filter(|_| folder.failed.is_none());
        let is_there = |path: &str| match files {
            Some(files) => files.place(path).is_some(),
            None => folder.failed.is_none(),
        };
        let lost: Vec<_> = self
            .side
            .files
            .viewers()
            .filter(|(place, viewer)| {
                viewer.unsaved && folder.path.as_deref() == Some(*place) && !is_there(&viewer.path)
            })
            .map(|(_, viewer)| {
                let path = text(&viewer.path).size(13).wrapping(text::Wrapping::None);
                let line = row![file_icon(name_of(&viewer.path), 16.0, p), path].spacing(6);
                button(line.align_y(Center))
                    .width(Fill)
                    .padding([5, 8])
                    .clip(true)
                    .style(styles::ghost(p))
                    .on_press(message(Event::Open(tab, viewer.path.clone())))
                    .into()
            })
            .collect();
        let is_open = !lost.is_empty();
        let title = container(text(ONLY_HERE).size(11).color(p.approval)).padding([4, 8]);
        let lost = column![title, column(lost)].padding(Padding::from([0, 8]).bottom(8));
        motion::unfold(lost, is_open, moves)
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
        let unsaved = self.side.files.viewers().filter(|(place, viewer)| {
            viewer.unsaved && folder.path.as_deref() == Some(*place)
        });
        let rows = Rows {
            unsaved: unsaved.filter_map(|(_, viewer)| files.place(&viewer.path)).collect(),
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
        let act = |name, style: Style, event| {
            let press = (!viewer.saving).then(|| message(event));
            let name = text(name).size(12).wrapping(text::Wrapping::None);
            button(name).padding([4, 9]).style(style).on_press_maybe(press)
        };
        let since = viewer.since.filter(|_| viewer.unsaved && viewer.clash.is_none());
        let save = since.map(|since| {
            let discard = act(DISCARD, Box::new(styles::ghost(p)), Event::Discard(tab));
            let save = act(SAVE, Box::new(styles::primary(p)), Event::Save(tab));
            motion::pop(row![discard, container(save).id("file-save")].spacing(2), since)
        });
        let taken = if save.is_some() { 120.0 } else { 0.0 };
        let tools = row![
            save,
            copy(Copied::Path, "file-copy-path", "Copy path"),
            copy(Copied::Contents, "file-copy", "Copy contents"),
            self.bar_button("file-reveal", Icon::FolderOpen, "Reveal in Finder", false, reveal),
            end
        ]
        .align_y(Center)
        .spacing(2);
        let room = (width - 4.0 * 34.0 - 48.0 - taken) / 7.0;
        let (inside, name) = heading(&viewer.path, room as usize);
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
            Some(Body::Text(_, code)) => (5, self.files_code(tab, viewer, code)),
        };
        let said = match (&viewer.clash, viewer.fixed) {
            (Some(Clash::Changed(_)), _) => {
                let reload = act(RELOAD, Box::new(styles::ghost(p)), Event::Discard(tab));
                let over = act(OVERWRITE, Box::new(styles::outline(p)), Event::Overwrite(tab));
                Some((CHANGED, p.approval, row![reload, over]))
            }
            (Some(Clash::Gone(note)), _) => {
                let discard = act(DISCARD, Box::new(styles::outline(p)), Event::Discard(tab));
                Some((*note, p.approval, row![discard]))
            }
            (Some(Clash::Failed(error)), _) => {
                let discard = act(DISCARD, Box::new(styles::ghost(p)), Event::Discard(tab));
                let retry = act(RETRY, Box::new(styles::outline(p)), Event::Save(tab));
                Some((error.as_str(), p.failed, row![discard, retry]))
            }
            (None, Some(fixed)) => Some((fixed, p.muted_foreground, row![])),
            (None, None) => None,
        };
        let is_said = said.is_some();
        let said = said.map(|(said, color, choices)| {
            let said = container(text(said).size(12).color(color)).width(Fill);
            let said = row![said, choices.spacing(4)].spacing(8).align_y(Center);
            let under = rule::horizontal(1).style(styles::divider(styles::over(p.background, p.border)));
            column![container(said).padding([5, 14]), under]
        });
        let said = motion::unfold(said.unwrap_or_else(|| column![]), is_said, moves);
        // From one of these to another there is nothing to scroll, but in the last one.
        let body = arrival(body, (viewer.number, scene), p.background, moves);
        column![heading, line, said, container(body).width(Fill).height(Fill)].width(Fill).into()
    }

    fn files_code<'a>(&'a self, tab: TabId, viewer: &'a Viewer, code: &'a Code) -> Element<'a, Message> {
        let p = self.palette;
        let editor = Editor {
            id: iced::advanced::widget::Id::new(CODE),
            palette: p,
            code,
            colors: viewer.colors.clone(),
            shade: viewer.shade,
            fixed: viewer.fixed.is_some(),
            hint: EMPTY_FILE,
            on_act: Box::new(move |act| message(Event::Act(tab, act))),
        };
        scrollable(editor)
            .id(TEXT)
            .width(Fill)
            .height(Fill)
            .style(styles::scrollbar(p))
            .on_scroll(move |seen| scrolled(tab, Part::File, seen))
            .into()
    }
}

/// How a button looks.
type Style = Box<dyn Fn(&iced::Theme, button::Status) -> button::Style>;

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
