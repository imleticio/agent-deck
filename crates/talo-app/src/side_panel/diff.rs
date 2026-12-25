//! What changed in the thread's folder: a scope to choose, and its files one under another, each with a
//! heading that folds it and stays while its lines are read. Only what is near what is seen is there; the
//! rest is room. The lines are read, and colored, out of the window's thread.

use std::collections::{HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::ops::Range;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use iced::advanced::text::Highlighter as _;
use iced::highlighter::{self, Highlighter};
use iced::widget::operation::{self, AbsoluteOffset};
use iced::widget::{
    Column, button, column, container, responsive, row, rule, scrollable, space, text,
};
use iced::{Center, Color, Element, Fill, Font, Length, Padding, Task};
use talo_core::diff::{self as changes, Change, Content, Scope};
use talo_core::errors::AppError;

use self::parts::{Section, apart, sections, segments};
use super::{At, Kind, TabId};
use crate::code_view::{self, code_view};
use crate::icons::{Icon, icon};
use crate::popover::{Key, popover};
use crate::theme::{Mode, Palette};
use crate::{App, Message, medium, motion, off_thread, styles, truncate};

mod parts;

pub const BINARY: &str = "Binary file not shown";
pub const TOO_LARGE: &str = "File too large to show";
pub const SHOW_DIFF: &str = "Show diff";
pub const NO_REPOSITORY: &str = "This thread has no repository";
pub const RETRY: &str = "Retry";
pub const READING: &str = "Reading the changes…";

/// A file with more lines starts folded.
pub const LARGE: usize = 1_500;

/// What takes longer than this is said to be going on.
const LATE: Duration = Duration::from_millis(250);

/// The heights of the heading of a file and of the words in the place of its lines.
const HEADING: f32 = 36.0;
const NOTE: f32 = 48.0;

/// Sections that are there from the first one on screen on: more than fit in any window.
const SECTIONS: usize = 48;
/// How far out of what is seen the lines are colored already.
const AHEAD: f32 = 1_200.0;

/// The characters of a line that are drawn, of one that is colored, and the lines of a file that is.
const LONGEST: usize = 2_000;
const COLORED: usize = 500;
const COLORED_LINES: usize = 20_000;
const TAB: usize = 4;

const FILES: &str = "diff-files";
const ITEM: f32 = 30.0;
const SEEN: f32 = 360.0;
/// The width of a character of a path.
const LETTER: f32 = 7.0;

fn scroll_id() -> iced::advanced::widget::Id {
    iced::advanced::widget::Id::new("diff")
}

#[derive(Debug, Clone)]
pub enum Event {
    /// Opens the diff on a scope.
    Open(Scope),
    Scope(Scope),
    /// Also `Retry`.
    Refresh,
    /// The answer to the request `number` of a tab.
    Read { tab: TabId, number: u64, result: Result<Arc<Changes>, AppError> },
    /// The list of the files.
    ListScrolled(f32),
    /// That request takes long.
    Late { tab: TabId, number: u64 },
    /// The colors of the lines `id`.
    Colored { tab: TabId, id: u64, colors: Colors },
    Scrolled { tab: TabId, y: f32, height: f32 },
    /// A click on the heading of a file.
    Fold(u64),
    /// Shows the lines of a large one.
    Show(u64),
    /// The list of the files.
    List,
    Key(Key),
    /// Goes to a file.
    Go(u64),
}

/// Where each color of a line ends, in bytes, for the lines of a file.
type Colors = Arc<Vec<Vec<(usize, Color)>>>;

#[derive(Default)]
pub(crate) struct Diffs {
    tabs: HashMap<TabId, Tab>,
    /// The last number given to a request or to the lines of a file.
    last: u64,
    /// The scope to open the tab on.
    asked: Option<Scope>,
}

#[derive(Default)]
struct Tab {
    folder: Option<String>,
    scope: Scope,
    /// The request whose answer is waited for.
    number: Option<u64>,
    /// What it asked for.
    reads: Scope,
    late: bool,
    /// Something changed since it was asked.
    again: bool,
    error: Option<AppError>,
    shown: Option<Shown>,
    /// Those folded or unfolded by a click, by their keys, and the large ones that are shown.
    folds: HashMap<u64, bool>,
    revealed: HashSet<u64>,
    /// How far it is scrolled, and the height that is seen.
    offset: f32,
    height: f32,
    /// The files whose lines are being colored: one at a time.
    coloring: Option<u64>,
    /// The marked file of the list, while it is open, and since when.
    list: Option<usize>,
    list_since: Option<Instant>,
    /// How far it is scrolled.
    list_offset: f32,
}

/// What was read, ready to be drawn.
#[derive(Debug)]
pub struct Changes {
    scope: Scope,
    branch: Option<String>,
    base: Option<String>,
    counts: (u64, u64),
    left_out: usize,
    files: Vec<Arc<File>>,
}

#[derive(Debug, PartialEq)]
struct File {
    /// Its own among the others, also when it is read again.
    key: u64,
    /// With its `/`; empty in the first folder.
    folder: String,
    name: String,
    old_path: Option<String>,
    change: Change,
    counts: (u64, u64),
    body: Body,
}

#[derive(Debug, PartialEq)]
enum Body {
    Rows(Rows),
    /// Why there are none.
    Note(&'static str),
}

#[derive(Debug, PartialEq)]
struct Rows {
    rows: Vec<Row>,
    /// Without those between hunks.
    lines: usize,
    longest: usize,
    /// The digits of the largest number.
    digits: usize,
}

#[derive(Debug, PartialEq)]
struct Row {
    kind: RowKind,
    old: Option<u32>,
    new: Option<u32>,
    text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RowKind {
    Same,
    Added,
    Removed,
    /// Between two hunks, or after a line without a line break.
    Note,
}

struct Shown {
    changes: Arc<Changes>,
    /// For each file: the version of its lines, and their colors once they are known.
    drawn: Vec<(u64, Option<Colors>)>,
    longest: usize,
}

impl File {
    fn new(file: changes::File) -> Self {
        let mut hasher = DefaultHasher::new();
        (&file.path, file.change).hash(&mut hasher);
        let cut = file.path.trim_end_matches('/').rfind('/').map_or(0, |slash| slash + 1);
        let (folder, name) = file.path.split_at(cut);
        let body = match file.content {
            Content::Binary => Body::Note(BINARY),
            Content::TooLarge => Body::Note(TOO_LARGE),
            Content::Repository => Body::Note("Another Git repository"),
            Content::Hunks(hunks) if hunks.is_empty() => Body::Note(match file.change {
                Change::Renamed => "Renamed without changes",
                Change::Modified => "Only its permissions changed",
                Change::Added | Change::Deleted => "Empty file",
            }),
            Content::Hunks(hunks) => Body::Rows(Rows::new(hunks)),
        };
        Self {
            key: hasher.finish(),
            folder: folder.to_owned(),
            name: name.to_owned(),
            old_path: file.old_path,
            change: file.change,
            counts: (file.added, file.removed),
            body,
        }
    }

    fn rows(&self) -> Option<&Rows> {
        match &self.body {
            Body::Rows(rows) => Some(rows),
            Body::Note(_) => None,
        }
    }

    fn is_large(&self) -> bool {
        self.rows().is_some_and(|rows| rows.lines > LARGE)
    }

    /// What names the language of its lines.
    fn token(&self) -> &str {
        self.name.rsplit_once('.').map_or(&*self.name, |(_, extension)| extension)
    }
}

impl Rows {
    fn new(hunks: Vec<changes::Hunk>) -> Self {
        use changes::Kind;
        let of = |kind: Kind| {
            let lines = hunks.iter().flat_map(|hunk| &hunk.lines);
            lines.filter(move |line| line.kind == kind).map(|line| line.text.ends_with('\r'))
        };
        // Otherwise two lines would seem the same.
        let breaks: HashSet<bool> = of(Kind::Added).chain(of(Kind::Removed)).collect();
        let marked = breaks.len() > 1;
        let mut rows = Vec::new();
        let (mut lines, mut next) = (0, 1);
        for hunk in hunks {
            let skipped = hunk.start.saturating_sub(next);
            if skipped > 0 || !rows.is_empty() {
                let plural = if skipped == 1 { "" } else { "s" };
                let skipped = (skipped > 0)
                    .then(|| format!("{} unmodified line{plural}", grouped(skipped as usize)));
                let within = Some(hunk.within).filter(|within| !within.is_empty());
                let words = skipped.into_iter().chain(within).collect::<Vec<_>>().join("  ·  ");
                rows.push(Row { kind: RowKind::Note, old: None, new: None, text: clean(&words, false) });
            }
            next = hunk.start;
            for line in hunk.lines {
                next = line.new.map_or(next, |new| new + 1);
                let (kind, text) = match line.kind {
                    Kind::Same => (RowKind::Same, clean(&line.text, false)),
                    Kind::Added => (RowKind::Added, clean(&line.text, marked)),
                    Kind::Removed => (RowKind::Removed, clean(&line.text, marked)),
                    Kind::NoLineBreak => (RowKind::Note, "No newline at end of file".to_owned()),
                };
                lines += usize::from(kind != RowKind::Note);
                rows.push(Row { kind, old: line.old, new: line.new, text });
            }
        }
        let longest = rows.iter().map(|row| code_view::width(&row.text)).max().unwrap_or(0) + 2;
        let last = rows.iter().filter_map(|row| row.old.max(row.new)).max().unwrap_or(1);
        Self { lines, longest, digits: last.to_string().len(), rows }
    }
}

/// `text` as it is drawn: tabs as spaces, what is not seen or turns the text around as `�`, and no more
/// than [`LONGEST`] characters. If it ends in `\r`, that is seen only when it is `marked`.
fn clean(text: &str, marked: bool) -> String {
    let (text, end) = match text.strip_suffix('\r') {
        Some(text) => (text, if marked { "␍" } else { "" }),
        None => (text, ""),
    };
    let mut shown = String::with_capacity(text.len());
    let mut length = 0;
    for letter in text.chars() {
        if length >= LONGEST {
            shown.push('…');
            return shown;
        }
        match letter {
            '\t' => {
                let spaces = TAB - length % TAB;
                shown.extend(std::iter::repeat_n(' ', spaces));
                length += spaces - 1;
            }
            '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{200b}' | '\u{feff}'
            | '\u{200e}' | '\u{200f}' | '\u{61c}' | '\u{2060}' => {
                shown.push('\u{fffd}');
            }
            letter if letter.is_control() => shown.push('\u{fffd}'),
            letter => shown.push(letter),
        }
        length += 1;
    }
    shown + end
}

/// `5000` as `5,000`.
fn grouped(number: usize) -> String {
    let digits = number.to_string();
    let mut words = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            words.push(',');
        }
        words.push(digit);
    }
    words
}

/// `folder` and `name` in at most `most` characters: the start of the folder goes first.
fn fitted(folder: &str, name: &str, most: usize) -> (String, String) {
    let name = truncate(name, most.max(8));
    let room = most.saturating_sub(name.chars().count());
    let length = folder.chars().count();
    if length <= room {
        return (folder.to_owned(), name);
    }
    if room < 3 {
        return (String::new(), name);
    }
    let end: String = folder.chars().skip(length - (room - 1)).collect();
    (format!("…{end}"), name)
}

async fn read(folder: PathBuf, scope: Scope) -> Result<Arc<Changes>, AppError> {
    let read = changes::read(folder, scope).await?;
    let ready = off_thread(move || {
        Arc::new(Changes {
            scope,
            counts: read.counts(),
            branch: read.branch,
            base: read.base,
            left_out: read.left_out,
            files: read.files.into_iter().map(|file| Arc::new(File::new(file))).collect(),
        })
    });
    ready.await.ok_or_else(|| AppError::new("diff", "The changes could not be shown."))
}

/// The colors of the lines of `file` in its language. What was removed goes on from what was before it,
/// and what was added too.
fn colored(file: &File, theme: highlighter::Theme) -> Vec<Vec<(usize, Color)>> {
    let settings = highlighter::Settings { theme, token: file.token().to_owned() };
    let start = || Highlighter::new(&settings);
    let (mut old, mut new) = (start(), start());
    let rows = file.rows().map(|rows| &rows.rows[..]).unwrap_or_default();
    let color = |side: &mut Highlighter, text: &str| -> Vec<(usize, Color)> {
        let parts = side.highlight_line(text);
        parts.filter_map(|(part, look)| Some((part.end, look.color()?))).collect()
    };
    let rows = rows.iter().map(|row| {
        let (before, after) = match row.kind {
            RowKind::Note => {
                (old, new) = (start(), start());
                return Vec::new();
            }
            RowKind::Same => (true, true),
            RowKind::Added => (false, true),
            RowKind::Removed => (true, false),
        };
        if row.text.len() > COLORED {
            return Vec::new();
        }
        let before = before.then(|| color(&mut old, &row.text));
        let after = after.then(|| color(&mut new, &row.text));
        after.or(before).unwrap_or_default()
    });
    rows.collect()
}

impl Tab {
    /// Whether the lines of a file, or what is in their place, are under its heading.
    fn is_open(&self, file: &File) -> bool {
        self.folds.get(&file.key).copied().unwrap_or(true)
    }

    /// Whether it has its lines there, and not only how many they are.
    fn has_lines(&self, file: &File) -> bool {
        !file.is_large() || self.revealed.contains(&file.key)
    }

    /// The height of a file that does not move.
    fn height_of(&self, file: &File) -> f32 {
        let body = match file.rows() {
            _ if !self.is_open(file) => 0.0,
            Some(rows) if self.has_lines(file) => rows.rows.len() as f32 * code_view::LINE,
            _ => NOTE,
        };
        HEADING + body
    }

    /// Where each file starts, and the end of the last one.
    fn tops(&self, files: &[Arc<File>]) -> Vec<f32> {
        let mut end = 0.0;
        let mut tops = vec![0.0];
        for file in files {
            end += self.height_of(file);
            tops.push(end);
        }
        tops
    }

    /// How far it is scrolled, if that is still there.
    fn scrolled(&self, tops: &[f32]) -> f32 {
        let end = tops.last().copied().unwrap_or(0.0);
        self.offset.min(end - self.height).max(0.0)
    }

    /// The files that are there: from the one before the first that is seen.
    fn near(&self, tops: &[f32]) -> Range<usize> {
        let first = tops.partition_point(|top| *top <= self.scrolled(tops)).saturating_sub(2);
        first..(first + SECTIONS).min(tops.len() - 1)
    }

    fn place(&self, key: u64) -> Option<usize> {
        self.shown.as_ref()?.changes.files.iter().position(|file| file.key == key)
    }

    /// Shows `changes` in the place of what there was; what is the same stays as it is. The offset to
    /// scroll to, if what is above what is seen has another height now.
    fn take(&mut self, changes: Arc<Changes>, last: &mut u64) -> Option<f32> {
        let mut before = HashMap::new();
        let mut anchor = None;
        let again = self.shown.as_ref().is_some_and(|shown| shown.changes.scope == changes.scope);
        if let Some(shown) = self.shown.take() {
            let files = &shown.changes.files;
            let tops = self.tops(files);
            let offset = self.scrolled(&tops);
            let first = tops.partition_point(|top| *top <= offset).saturating_sub(1);
            anchor = files.get(first).map(|file| (file.key, offset - tops[first]));
            let files = files.iter().cloned().zip(shown.drawn);
            before.extend(files.map(|(file, drawn)| (file.key, (file, drawn))));
        }
        let drawn = changes.files.iter().map(|file| match before.remove(&file.key) {
            Some((same, drawn)) if same == *file => drawn,
            _ => {
                *last += 1;
                (*last, None)
            }
        });
        let drawn = drawn.collect();
        let longest = changes.files.iter().filter_map(|file| file.rows()).map(|rows| rows.longest);
        let longest = longest.max().unwrap_or(0);
        let tops = self.tops(&changes.files);
        // At the start, what comes before it is seen.
        let place = anchor.filter(|_| again && self.offset > 0.0).and_then(|(key, inside)| {
            let place = changes.files.iter().position(|file| file.key == key)?;
            // Of a shorter one, its end.
            Some(tops[place] + inside.min(tops[place + 1] - tops[place]))
        });
        self.shown = Some(Shown { changes, drawn, longest });
        let now = if again { place.unwrap_or(self.offset) } else { 0.0 };
        let moved = self.error.take().is_some() || !again || (now - self.offset).abs() > 0.5;
        self.offset = now;
        moved.then_some(now)
    }
}

/// The lines of a file, for [`code_view`].
struct Lines<'a> {
    file: &'a File,
    rows: &'a Rows,
    version: u64,
    colors: Option<&'a Colors>,
    longest: usize,
    palette: &'static Palette,
}

impl code_view::Lines for Lines<'_> {
    fn count(&self) -> usize {
        self.rows.rows.len()
    }

    fn line(&self, index: usize) -> code_view::Line {
        let p = self.palette;
        let row = &self.rows.rows[index];
        let number = |number: Option<u32>| number.map(|it| it.to_string()).unwrap_or_default();
        // One that was not there, or is not any more, has only one side.
        let columns = match self.file.change {
            Change::Added => vec![number(row.new)],
            Change::Deleted => vec![number(row.old)],
            Change::Modified | Change::Renamed => vec![number(row.old), number(row.new)],
        };
        let (sign, color) = match row.kind {
            RowKind::Added => ("+ ", p.done),
            RowKind::Removed => ("- ", p.destructive),
            RowKind::Same | RowKind::Note => ("  ", p.muted_foreground),
        };
        let mut text = vec![(sign.to_owned(), color)];
        if row.kind == RowKind::Note {
            text.push((row.text.clone(), p.muted_foreground));
        } else {
            let colors = self.colors.and_then(|colors| colors.get(index));
            let mut start = 0;
            for (end, color) in colors.into_iter().flatten() {
                if let Some(part) = row.text.get(start..*end) {
                    text.push((part.to_owned(), *color));
                    start = *end;
                }
            }
            text.push((row.text[start..].to_owned(), p.foreground));
        }
        let background = match row.kind {
            RowKind::Same => None,
            RowKind::Added | RowKind::Removed => Some(styles::line_wash(p, color)),
            RowKind::Note => Some(styles::diff_note(p)),
        };
        code_view::Line { columns, text, background, button: false }
    }

    fn columns(&self) -> Vec<usize> {
        let sides = if matches!(self.file.change, Change::Added | Change::Deleted) { 1 } else { 2 };
        vec![self.rows.digits; sides]
    }

    fn longest(&self) -> usize {
        self.longest
    }

    fn version(&self) -> u64 {
        self.version
    }
}

impl App {
    pub(crate) fn diff_event(&mut self, event: Event) -> Task<Message> {
        // What was asked before goes on in the tab that asked.
        match event {
            Event::Open(scope) => return self.open_diff(scope),
            Event::Read { tab, number, result } => return self.diff_read(tab, number, result),
            Event::Late { tab, number } => {
                if let Some(tab) = self.side.diff.tabs.get_mut(&tab) {
                    tab.late = tab.number == Some(number);
                    let other = tab.shown.as_ref().is_some_and(|it| it.changes.scope != tab.scope);
                    if tab.late && other {
                        // What was there is not shown any more.
                        tab.offset = 0.0;
                    }
                }
                return Task::none();
            }
            Event::Colored { tab, id, colors } => {
                self.side.diff.last += 1;
                let version = self.side.diff.last;
                if let Some(it) = self.side.diff.tabs.get_mut(&tab) {
                    it.coloring = None;
                    let drawn = it.shown.iter_mut().flat_map(|shown| &mut shown.drawn);
                    if let Some(drawn) = drawn.into_iter().find(|(there, _)| *there == id) {
                        *drawn = (version, Some(colors));
                    }
                }
                return self.color_lines(tab);
            }
            Event::Scrolled { tab, y, height } => {
                if let Some(it) = self.side.diff.tabs.get_mut(&tab) {
                    (it.offset, it.height) = (y, height);
                }
                return self.color_lines(tab);
            }
            _ => {}
        }
        let Some((id, Kind::Diff)) = self.side_tab() else {
            return Task::none();
        };
        let Some(tab) = self.side.diff.tabs.get_mut(&id) else {
            return Task::none();
        };
        match event {
            Event::Scope(scope) => {
                if tab.scope != scope {
                    (tab.scope, tab.list) = (scope, None);
                    if tab.error.take().is_some() {
                        tab.offset = 0.0;
                    }
                    return self.read_diff(id);
                }
            }
            Event::Refresh => return self.read_diff(id),
            Event::Fold(key) => {
                let Some(place) = tab.place(key) else {
                    return Task::none();
                };
                let mut to = None;
                if let Some(shown) = &tab.shown {
                    let files = &shown.changes.files;
                    let open = tab.is_open(&files[place]);
                    let tops = tab.tops(files);
                    // Its heading stays at the top; under it would be the next files.
                    to = (open && tab.scrolled(&tops) > tops[place]).then_some(tops[place]);
                    tab.folds.insert(key, !open);
                }
                return Task::batch([self.scroll_diff(id, to), self.color_lines(id)]);
            }
            Event::Show(key) => {
                tab.revealed.insert(key);
                return self.color_lines(id);
            }
            Event::List => {
                tab.list_since = Some(Instant::now());
                tab.list = match (tab.list, &tab.shown) {
                    (None, Some(shown)) if !shown.changes.files.is_empty() => {
                        let tops = tab.tops(&shown.changes.files);
                        let first = tops.partition_point(|top| *top <= tab.scrolled(&tops));
                        Some(first.clamp(1, shown.changes.files.len()) - 1)
                    }
                    _ => None,
                };
                return self.show_marked_file(id);
            }
            Event::ListScrolled(y) => tab.list_offset = y,
            Event::Key(Key::Escape) => tab.list = None,
            Event::Key(Key::Enter) => {
                let marked = tab.list.zip(tab.shown.as_ref());
                let file = marked.and_then(|(at, shown)| Some(shown.changes.files.get(at)?.key));
                if let Some(key) = file {
                    return self.diff_event(Event::Go(key));
                }
            }
            Event::Key(key @ (Key::Up | Key::Down)) => {
                let last = tab.shown.as_ref().map_or(0, |shown| shown.changes.files.len());
                if let Some(marked) = &mut tab.list {
                    *marked = match key {
                        Key::Up => marked.saturating_sub(1),
                        _ => (*marked + 1).min(last.saturating_sub(1)),
                    };
                }
                return self.show_marked_file(id);
            }
            Event::Go(key) => {
                tab.list = None;
                tab.folds.insert(key, true);
                let place = tab.place(key);
                let top = place.zip(tab.shown.as_ref());
                let top = top.map(|(place, shown)| tab.tops(&shown.changes.files)[place]);
                return Task::batch([self.scroll_diff(id, top), self.color_lines(id)]);
            }
            _ => {}
        }
        Task::none()
    }

    /// Opens the diff on the changes of `scope`.
    pub(crate) fn open_diff(&mut self, scope: Scope) -> Task<Message> {
        self.side.diff.asked = Some(scope);
        self.open_tab(Kind::Diff).1
    }

    pub(super) fn diff_shown(&mut self, at: &At) -> Task<Message> {
        let asked = self.side.diff.asked.take();
        let tab = self.side.diff.tabs.entry(at.tab).or_default();
        tab.list = None;
        if tab.folder != at.folder {
            // Nothing of another folder stays.
            *tab = Tab { folder: at.folder.clone(), scope: tab.scope, ..Tab::default() };
        }
        tab.scope = asked.unwrap_or(tab.scope);
        let offset = tab.offset;
        // It is drawn again from its start when its tab or its thread comes back.
        let scroll = self.scroll_diff(at.tab, Some(offset));
        Task::batch([scroll, self.read_diff(at.tab)])
    }

    pub(super) fn diff_closed(&mut self, tab: TabId) {
        self.side.diff.tabs.remove(&tab);
    }

    pub(super) fn diff_title(&self, _tab: TabId) -> Option<String> {
        None
    }

    fn scroll_diff(&mut self, tab: TabId, to: Option<f32>) -> Task<Message> {
        let Some((y, tab)) = to.zip(self.side.diff.tabs.get_mut(&tab)) else {
            return Task::none();
        };
        tab.offset = y;
        operation::scroll_to(scroll_id(), AbsoluteOffset { x: None, y: Some(y) })
    }

    /// Scrolls the list of the files to the marked one.
    fn show_marked_file(&mut self, tab: TabId) -> Task<Message> {
        let Some(tab) = self.side.diff.tabs.get_mut(&tab) else {
            return Task::none();
        };
        let Some((marked, shown)) = tab.list.zip(tab.shown.as_ref()) else {
            return Task::none();
        };
        let end = shown.changes.files.len() as f32 * ITEM - SEEN;
        let y = (marked as f32 * ITEM - (SEEN - ITEM) / 2.0).min(end).max(0.0);
        tab.list_offset = y;
        operation::scroll_to(FILES, AbsoluteOffset { x: 0.0, y })
    }

    /// Asks for what changed. If that is asked already, once more after it: they do not pile up.
    fn read_diff(&mut self, id: TabId) -> Task<Message> {
        let diffs = &mut self.side.diff;
        let Some(tab) = diffs.tabs.get_mut(&id) else {
            return Task::none();
        };
        let Some(folder) = tab.folder.clone().map(PathBuf::from) else {
            return Task::none();
        };
        if tab.number.is_some() && tab.reads == tab.scope {
            tab.again = true;
            return Task::none();
        }
        diffs.last += 1;
        let number = diffs.last;
        let scope = tab.scope;
        (tab.number, tab.reads, tab.late, tab.again) = (Some(number), scope, false, false);
        let read = Task::perform(read(folder, scope), move |result| {
            Message::Diff(Event::Read { tab: id, number, result })
        });
        let late = Task::perform(off_thread(|| std::thread::sleep(LATE)), move |_| {
            Message::Diff(Event::Late { tab: id, number })
        });
        Task::batch([read, late])
    }

    fn diff_read(
        &mut self,
        id: TabId,
        number: u64,
        result: Result<Arc<Changes>, AppError>,
    ) -> Task<Message> {
        let diffs = &mut self.side.diff;
        // Another thing was asked since then.
        let tab = diffs.tabs.get_mut(&id).filter(|tab| tab.number == Some(number));
        let Some(tab) = tab else {
            return Task::none();
        };
        (tab.number, tab.late) = (None, false);
        let again = std::mem::take(&mut tab.again);
        let to = match result {
            Ok(changes) => tab.take(changes, &mut diffs.last),
            Err(error) => {
                tab.error = Some(error);
                tab.list = None;
                None
            }
        };
        let count = tab.shown.as_ref().map_or(0, |shown| shown.changes.files.len());
        tab.list = tab.list.filter(|_| count > 0).map(|marked| marked.min(count - 1));
        // Of another thread, it is scrolled when it comes back.
        let to = to.filter(|_| self.side_tab().is_some_and(|(shown, _)| shown == id));
        let scroll = self.scroll_diff(id, to);
        let more = if again { self.read_diff(id) } else { Task::none() };
        Task::batch([scroll, self.color_lines(id), more])
    }

    /// Colors the lines of the next file that is seen without colors.
    fn color_lines(&mut self, id: TabId) -> Task<Message> {
        let theme = match self.mode {
            Mode::Dark => highlighter::Theme::Base16Ocean,
            Mode::Light => highlighter::Theme::InspiredGitHub,
        };
        let Some(tab) = self.side.diff.tabs.get_mut(&id) else {
            return Task::none();
        };
        let Some(shown) = tab.shown.as_ref().filter(|_| tab.coloring.is_none()) else {
            return Task::none();
        };
        let files = &shown.changes.files;
        let tops = tab.tops(files);
        let offset = tab.scrolled(&tops);
        let seen = offset - AHEAD..offset + tab.height + AHEAD;
        let next = tab.near(&tops).find(|index| {
            let file = &files[*index];
            let colors = file.rows().is_some_and(|rows| rows.rows.len() <= COLORED_LINES);
            let near = tops[*index] < seen.end && tops[*index + 1] > seen.start;
            colors && near && shown.drawn[*index].1.is_none() && tab.is_open(file) && tab.has_lines(file)
        });
        let Some(next) = next else {
            return Task::none();
        };
        let (file, id_of_lines) = (files[next].clone(), shown.drawn[next].0);
        tab.coloring = Some(id_of_lines);
        let color = off_thread(move || Arc::new(colored(&file, theme)));
        Task::perform(color, move |colors| {
            let colors = colors.unwrap_or_default();
            Message::Diff(Event::Colored { tab: id, id: id_of_lines, colors })
        })
    }

    /// The scope of the diff that is shown.
    pub fn diff_scope(&self) -> Option<Scope> {
        self.shown_diff().map(|tab| tab.scope)
    }

    /// Whether what git says of the diff that is shown came already.
    pub fn diff_is_read(&self) -> bool {
        self.shown_diff().is_some_and(|tab| tab.number.is_none())
    }

    /// How far the diff that is shown is scrolled.
    pub fn diff_offset(&self) -> Option<f32> {
        self.shown_diff().map(|tab| tab.offset)
    }

    /// The lines of the file `path` of the diff that is shown, each with its numbers and its sign, as they
    /// are drawn.
    pub fn diff_lines(&self, path: &str) -> Option<Vec<String>> {
        use code_view::Lines as _;
        let shown = self.shown_diff()?.shown.as_ref()?;
        let files = shown.changes.files.iter();
        let place = files.clone().position(|file| format!("{}{}", file.folder, file.name) == path)?;
        let lines = self.lines_of(shown, place)?;
        let line = |index| {
            let line = lines.line(index);
            let text: String = line.text.into_iter().map(|(text, _)| text).collect();
            format!("{}|{text}", line.columns.join(","))
        };
        Some((0..lines.count()).map(line).collect())
    }

    /// Whether the lines of the file `path` have the colors of their language.
    pub fn diff_colored(&self, path: &str) -> bool {
        let shown = self.shown_diff().and_then(|tab| tab.shown.as_ref());
        shown.is_some_and(|shown| {
            let mut files = shown.changes.files.iter().zip(&shown.drawn);
            files.any(|(file, (_, colors))| {
                format!("{}{}", file.folder, file.name) == path && colors.is_some()
            })
        })
    }

    fn shown_diff(&self) -> Option<&Tab> {
        let (tab, _) = self.side_tab().filter(|(_, kind)| *kind == Kind::Diff)?;
        self.side.diff.tabs.get(&tab)
    }

    fn lines_of<'a>(&self, shown: &'a Shown, place: usize) -> Option<Lines<'a>> {
        let file = &*shown.changes.files[place];
        let (version, colors) = &shown.drawn[place];
        Some(Lines {
            file,
            rows: file.rows()?,
            version: *version,
            colors: colors.as_ref(),
            longest: shown.longest,
            palette: self.palette,
        })
    }

    pub(super) fn diff_view(&self, at: &At) -> Element<'_, Message> {
        let p = self.palette;
        let Some(tab) = self.side.diff.tabs.get(&at.tab) else {
            return space().into();
        };
        if at.folder.is_none() {
            return self.diff_note(NO_REPOSITORY.to_owned(), false);
        }
        // Not as if it was of the scope that is chosen, unless that comes at once.
        let shown = tab.shown.as_ref();
        let shown = shown.filter(|shown| shown.changes.scope == tab.scope || !tab.late);
        let content = if let Some(error) = &tab.error {
            self.diff_note(error.message.clone(), error.kind != changes::NO_BASE)
        } else if let Some(shown) = shown {
            if shown.changes.files.is_empty() {
                let words = match &shown.changes.base {
                    Some(base) => format!("No changes against {base}"),
                    None => "No uncommitted changes".to_owned(),
                };
                self.diff_note(words, false)
            } else {
                self.files_diff(at.tab, tab, shown)
            }
        } else if tab.late {
            let dots = motion::dots(p.muted_foreground, 16.0, self.moves());
            let words = text(READING).size(13).color(p.muted_foreground);
            container(column![dots, words].spacing(10).align_x(Center)).center(Fill).into()
        } else {
            space().into()
        };
        let line = rule::horizontal(1).style(styles::divider(styles::over(p.background, p.border)));
        let content = container(content).width(Fill).height(Fill);
        apart(at.tab, column![self.diff_header(tab, shown), line, content])
    }

    /// `words` in the place of the files.
    fn diff_note(&self, words: String, retry: bool) -> Element<'_, Message> {
        let p = self.palette;
        let retry = retry.then(|| {
            button(text(RETRY).size(12))
                .padding([4, 10])
                .style(styles::outline(p))
                .on_press(Message::Diff(Event::Refresh))
        });
        let dim = styles::mix(p.background, p.muted_foreground, 0.6);
        let words = text(words).size(13).color(p.muted_foreground).align_x(Center);
        let note = column![icon(Icon::Diff, 20.0, dim), words, retry].spacing(12).align_x(Center);
        container(note).center(Fill).padding(24).into()
    }

    /// The scopes and `Refresh`; under them the files, what is compared and the lines in all.
    fn diff_header<'a>(&'a self, tab: &'a Tab, shown: Option<&'a Shown>) -> Element<'a, Message> {
        let p = self.palette;
        let scopes =
            [(Scope::Uncommitted, "Uncommitted"), (Scope::Branch, "Branch"), (Scope::All, "All changes")];
        let chosen = scopes.iter().position(|(scope, _)| *scope == tab.scope).unwrap_or(0);
        let options = scopes.map(|(scope, name)| {
            button(text(name).size(12).font(medium()))
                .padding([5, 10])
                .style(styles::segment(p, scope == tab.scope))
                .on_press(Message::Diff(Event::Scope(scope)))
                .into()
        });
        let mark = styles::over(p.background, p.accent);
        let options = segments(Vec::from(options), chosen, mark, self.moves());
        let refresh = Some(Message::Diff(Event::Refresh));
        let refresh = self.bar_button("diff-refresh", Icon::Reload, "Refresh", false, refresh);
        let waits = tab.late.then(|| motion::dots(p.muted_foreground, 12.0, self.moves()));
        let first = row![options, space::horizontal(), waits, refresh].spacing(8).align_y(Center);

        let shown = shown.filter(|_| tab.error.is_none());
        let quiet = |words: String| {
            text(words).size(12).color(p.muted_foreground).wrapping(text::Wrapping::None)
        };
        let second = shown.map(|shown| {
            let changes = &shown.changes;
            let count = changes.files.len() + changes.left_out;
            let words = format!("{} file{}", grouped(count), if count == 1 { "" } else { "s" });
            let control = button(
                row![text(words).size(12), icon(Icon::ChevronDown, 11.0, p.muted_foreground)]
                    .spacing(5)
                    .align_y(Center),
            )
            .padding([2, 0])
            .style(styles::ghost(p))
            .on_press_maybe((count > 0).then_some(Message::Diff(Event::List)));
            let list = tab.list.map(|marked| {
                let since = tab.list_since.filter(|_| self.moves());
                motion::pop(self.file_list(&changes.files, marked, tab.list_offset), since)
            });
            let control = popover(control, list, false, |key| Message::Diff(Event::Key(key)));
            let branch = truncate(changes.branch.as_deref().unwrap_or("HEAD"), 28);
            let compared = match &changes.base {
                Some(base) => format!("{branch} vs {}", truncate(base, 24)),
                None => branch,
            };
            let compared = container(quiet(compared)).width(Fill).clip(true);
            row![control, compared, counts(p, changes.counts)].spacing(12).align_y(Center)
        });
        let second = container(second).height(24).align_y(Center).width(Fill);
        let header = column![first, second].spacing(4);
        container(header).padding(Padding { left: 12.0, right: 14.0, top: 2.0, bottom: 8.0 }).into()
    }

    /// The files, to go to one. Only those near what is seen are there: there may be thousands.
    fn file_list<'a>(&'a self, files: &'a [Arc<File>], marked: usize, offset: f32) -> Element<'a, Message> {
        let p = self.palette;
        let seen = (SEEN / ITEM) as usize;
        let first = ((offset / ITEM) as usize).saturating_sub(seen).min(files.len());
        let last = (first + 3 * seen + 1).min(files.len());
        let room = |count: usize| space::vertical().height(count as f32 * ITEM);
        let lines = files.iter().enumerate().take(last).skip(first).map(|(index, file)| {
            let count = counts(p, file.counts);
            let line = row![letter(p, file.change), path(p, file, 30), space::horizontal(), count];
            button(line.spacing(8).align_y(Center).height(Fill))
                .width(Fill)
                .height(ITEM)
                .padding([0, 8])
                .style(styles::menu_item(p, index == marked))
                .on_press(Message::Diff(Event::Go(file.key)))
                .into()
        });
        let lines = column![room(first), Column::with_children(lines), room(files.len() - last)];
        let lines = scrollable(lines)
            .id(FILES)
            .style(styles::scrollbar(p))
            .on_scroll(|seen| Message::Diff(Event::ListScrolled(seen.absolute_offset().y)));
        container(container(lines).max_height(SEEN))
            .id("diff-list")
            .width(340)
            .padding(4)
            .style(styles::menu(p))
            .into()
    }

    /// The files with their lines, one under another.
    fn files_diff<'a>(&'a self, id: TabId, tab: &'a Tab, shown: &'a Shown) -> Element<'a, Message> {
        let p = self.palette;
        let files = &shown.changes.files;
        let list = responsive(move |size| {
            let tops = tab.tops(files);
            let near = tab.near(&tops);
            let end = tops[files.len()];
            let (above, below) = (tops[near.start], end - tops[near.end]);
            let near = near.map(|place| self.file_section(tab, shown, place, size.width));
            let bar = || scrollable::Scrollbar::new().width(6).scroller_width(6).margin(2);
            scrollable(sections(near.collect(), above, below, size.width))
                .id(scroll_id())
                .direction(scrollable::Direction::Both { vertical: bar(), horizontal: bar() })
                .width(Fill)
                .height(Fill)
                .style(styles::scrollbar(p))
                .on_scroll(move |seen| {
                    let (y, height) = (seen.absolute_offset().y, seen.bounds().height);
                    Message::Diff(Event::Scrolled { tab: id, y, height })
                })
                .into()
        });
        let left_out = shown.changes.left_out;
        let more = (left_out > 0).then(|| {
            let words = format!("{} more files are not shown", grouped(left_out));
            container(text(words).size(12).color(p.muted_foreground)).padding([6, 12])
        });
        column![container(list).height(Fill), more].into()
    }

    fn file_section<'a>(
        &'a self,
        tab: &'a Tab,
        shown: &'a Shown,
        place: usize,
        width: f32,
    ) -> Section<'a, Message> {
        let p = self.palette;
        let file = &*shown.changes.files[place];
        let open = tab.is_open(file);
        let chevron = if open { Icon::ChevronDown } else { Icon::ChevronRight };
        let numbers = counts(p, file.counts);
        // What the letter, the numbers and the room between them leave.
        let taken = 90 + 8 * (file.counts.0.to_string().len() + file.counts.1.to_string().len() + 2);
        let most = ((width - taken as f32) / LETTER).max(8.0) as usize;
        let line = row![
            icon(chevron, 12.0, p.muted_foreground),
            letter(p, file.change),
            container(path(p, file, most)).width(Fill).clip(true),
            numbers
        ];
        let heading = button(line.spacing(8).align_y(Center).height(Fill))
            .width(Fill)
            .height(HEADING - 1.0)
            .padding(Padding { left: 12.0, right: 14.0, ..Padding::ZERO })
            .style(styles::diff_heading(p))
            .on_press(Message::Diff(Event::Fold(file.key)));
        let line = rule::horizontal(1).style(styles::divider(styles::over(p.background, p.border)));

        let note = |words: String, show: Option<Element<'a, Message>>| {
            let words = text(words).size(12).color(p.muted_foreground);
            container(row![words, show].spacing(12).align_y(Center)).center_y(NOTE).padding([0, 32])
        };
        let lines = self.lines_of(shown, place).map(|lines| {
            code_view(lines, styles::mix(p.background, p.muted_foreground, 0.75), p.background, None)
        });
        let content: Element<'a, Message> = match (&file.body, lines) {
            (Body::Note(words), _) => note((*words).to_owned(), None).into(),
            (Body::Rows(rows), Some(lines)) if file.is_large() => {
                let show = button(text(SHOW_DIFF).size(12))
                    .padding([4, 10])
                    .style(styles::outline(p))
                    .on_press(Message::Diff(Event::Show(file.key)));
                let words = format!("Large diff ({} lines)", grouped(rows.lines));
                let revealed = tab.has_lines(file);
                let note = motion::unfold(note(words, Some(show.into())), !revealed, self.moves());
                column![note, motion::unfold(lines, revealed, self.moves())].into()
            }
            (Body::Rows(_), lines) => lines.unwrap_or_else(|| space().into()),
        };
        Section {
            key: file.key,
            heading: column![heading, line].into(),
            content: motion::unfold(content, open, self.moves()),
        }
    }
}

fn letter<'a>(p: &'static Palette, change: Change) -> Element<'a, Message> {
    let color = match change {
        Change::Added => p.done,
        Change::Modified => p.approval,
        Change::Deleted => p.destructive,
        Change::Renamed => p.working,
    };
    let letter = text(String::from(change.letter())).size(12).font(Font::MONOSPACE).color(color);
    container(letter).center_x(Length::Fixed(12.0)).into()
}

/// The path of `file` in at most `most` characters, its folder dim, and the one it had.
fn path<'a>(p: &'static Palette, file: &File, most: usize) -> Element<'a, Message> {
    let part = |words: String, color| {
        text(words).size(13).color(color).wrapping(text::Wrapping::None)
    };
    let (folder, name) = fitted(&file.folder, &file.name, most);
    let left = most.saturating_sub(folder.chars().count() + name.chars().count() + 3);
    let old = file.old_path.as_ref().filter(|_| left >= 8);
    let old = old.map(|old| {
        let cut = old.rfind('/').map_or(0, |slash| slash + 1);
        let (folder, name) = fitted(&old[..cut], &old[cut..], left);
        part(format!("  ← {folder}{name}"), p.muted_foreground)
    });
    row![part(folder, p.muted_foreground), part(name, p.foreground), old].into()
}

fn counts<'a>(p: &'static Palette, (added, removed): (u64, u64)) -> Element<'a, Message> {
    let part = |sign, count, color| {
        text(format!("{sign}{count}")).size(12).font(Font::MONOSPACE).color(color)
    };
    row![part('+', added, p.done), part('-', removed, p.destructive)].spacing(6).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn s4_a_line_is_drawn_without_what_would_hide_or_turn_it() {
        assert_eq!(clean("a\tb\r", false), "a   b");
        assert_eq!(clean("a\r", true), "a␍");
        assert_eq!(clean("a\u{202e}b\u{0}c\rd", false), "a\u{fffd}b\u{fffd}c\u{fffd}d");
        // To JavaScript the second one ends the line, and the comment.
        assert_eq!(clean("// a\u{2028}b\u{2029}c()", false), "// a\u{fffd}b\u{fffd}c()");
        assert_eq!(clean("a\u{200e}\u{200f}\u{61c}\u{2060}b", false), "a\u{fffd}\u{fffd}\u{fffd}\u{fffd}b");
        let joined = "👩\u{200d}💻 می\u{200c}خواهم";
        assert_eq!(clean(joined, false), joined);
        let long = clean(&"x".repeat(LONGEST + 5), false);
        assert_eq!((long.chars().count(), long.ends_with('…')), (LONGEST + 1, true));
    }

    #[test]
    fn s4_the_longest_line_has_room_for_wide_letters() {
        let line = |text: &str| changes::Line {
            kind: changes::Kind::Added,
            old: None,
            new: Some(1),
            text: text.to_owned(),
        };
        let longest = |lines: Vec<changes::Line>| {
            Rows::new(vec![changes::Hunk { start: 1, within: String::new(), lines }]).longest
        };
        assert_eq!(longest(vec![line(&"a".repeat(100))]), 102);
        assert_eq!(longest(vec![line(&"a".repeat(100)), line(&"漢".repeat(80))]), 162);
    }

    #[test]
    fn s4_a_path_loses_the_start_of_its_folder_first() {
        let of = |most| {
            let (folder, name) = fitted("crates/app/src/", "main.rs", most);
            format!("{folder}{name}")
        };
        assert_eq!(of(22), "crates/app/src/main.rs");
        assert_eq!(of(12), "…src/main.rs");
        assert_eq!(of(8), "main.rs");
        assert_eq!((grouped(5000), grouped(999), grouped(1234567)), ("5,000".into(), "999".into(), "1,234,567".into()));
    }
}
