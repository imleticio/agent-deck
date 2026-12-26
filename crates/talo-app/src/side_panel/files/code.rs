//! The text of an open file as it is edited: its lines, the caret with what is selected, and what can be
//! undone. It gives back, byte by byte, what nobody changed.

use std::sync::atomic::{AtomicU64, Ordering};

use unicode_segmentation::UnicodeSegmentation;

/// What is remembered to undo.
const STEPS: usize = 1000;

/// A place between two letters: a line, and a byte in it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub struct Place {
    pub line: usize,
    pub byte: usize,
}

/// How far the caret goes, or what is deleted from it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reach {
    Letter,
    Word,
    /// To an end of the line.
    Line,
    /// To an end of the file.
    File,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Edit {
    /// Puts it in the place of what is selected.
    Insert(String),
    /// Another line, with the space before this one.
    Enter,
    Indent,
    Outdent,
    Backspace(Reach),
    Delete(Reach),
    Left { reach: Reach, selects: bool },
    Right { reach: Reach, selects: bool },
    /// The caret goes there.
    To { place: Place, selects: bool },
    Word(Place),
    Line(Place),
    All,
    Undo,
    Redo,
}

/// Lines that became others, for who keeps something of each one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Change {
    pub line: usize,
    /// The lines after it that went away, and those that came.
    pub out: usize,
    pub into: usize,
}

/// Some text by its lines, and which of them end in `\r\n`; the last one has no end. As one text, a `\r`
/// alone before a `\n` would be another thing.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Piece {
    lines: Vec<String>,
    returns: Vec<bool>,
}

impl Piece {
    fn new(text: &str) -> Self {
        let (lines, returns) = split(text);
        Self { lines, returns }
    }

    fn is_empty(&self) -> bool {
        self.lines.len() == 1 && self.lines[0].is_empty()
    }

    fn last(&self) -> &str {
        self.lines.last().map_or("", String::as_str)
    }

    /// Whether a word can begin after it.
    fn ends_in_space(&self) -> bool {
        if self.last().is_empty() { self.lines.len() > 1 } else { self.last().ends_with(char::is_whitespace) }
    }

    /// Where it ends, when it begins at `at`.
    fn end(&self, at: Place) -> Place {
        let lines = self.lines.len() - 1;
        Place { line: at.line + lines, byte: self.last().len() + if lines == 0 { at.byte } else { 0 } }
    }

    /// With `next` after it.
    fn join(&mut self, next: Piece) {
        let last = self.lines.pop().unwrap_or_default();
        self.returns.pop();
        let first = self.lines.len();
        self.lines.extend(next.lines);
        self.returns.extend(next.returns);
        self.lines[first].insert_str(0, &last);
    }

    fn text(&self) -> String {
        let mut text = String::with_capacity(self.lines.iter().map(|line| line.len() + 2).sum());
        for (index, line) in self.lines.iter().enumerate() {
            if index > 0 {
                text.push_str(if self.returns[index - 1] { "\r\n" } else { "\n" });
            }
            text.push_str(line);
        }
        text
    }
}

/// Something done: at `at`, `out` became `into`.
#[derive(Debug, Clone)]
struct Step {
    at: Place,
    out: Piece,
    into: Piece,
    /// Whether the file began with its mark, before and after.
    marks: (bool, bool),
    /// What was selected before.
    before: (Place, Place),
    /// Letter by letter: the next one goes with it.
    typed: bool,
}

#[derive(Debug, Clone)]
pub struct Code {
    mark: bool,
    lines: Vec<String>,
    /// Whether each line ends in `\r\n`. The last one has no end.
    returns: Vec<bool>,
    anchor: Place,
    caret: Place,
    undo: Vec<Step>,
    redo: Vec<Step>,
    /// The caret was moved by hand since the last thing typed.
    apart: bool,
    version: u64,
    moved: u64,
}

const MARK: char = '\u{feff}';

fn next() -> u64 {
    static LAST: AtomicU64 = AtomicU64::new(1);
    LAST.fetch_add(1, Ordering::Relaxed)
}

/// The lines of `text` and which of them end in `\r\n`.
fn split(text: &str) -> (Vec<String>, Vec<bool>) {
    let mut lines = Vec::new();
    let mut returns = Vec::new();
    let mut pieces = text.split('\n').peekable();
    while let Some(piece) = pieces.next() {
        let is_last = pieces.peek().is_none();
        let line = piece.strip_suffix('\r').filter(|_| !is_last);
        returns.push(line.is_some());
        lines.push(line.unwrap_or(piece).to_owned());
    }
    (lines, returns)
}

fn is_word(letter: char) -> bool {
    letter.is_alphanumeric() || letter == '_'
}

/// Where the space that a line starts with ends.
fn margin(line: &str) -> usize {
    line.len() - line.trim_start_matches([' ', '\t']).len()
}

impl Code {
    pub fn new(raw: &str) -> Self {
        let text = raw.strip_prefix(MARK);
        let (lines, returns) = split(text.unwrap_or(raw));
        Self {
            mark: text.is_some(),
            lines,
            returns,
            anchor: Place::default(),
            caret: Place::default(),
            undo: Vec::new(),
            redo: Vec::new(),
            apart: false,
            version: next(),
            moved: next(),
        }
    }

    /// As it goes in the file.
    pub fn raw(&self) -> String {
        let mut raw = String::with_capacity(self.lines.iter().map(|line| line.len() + 2).sum());
        raw.extend(self.mark.then_some(MARK));
        let last = self.lines.len() - 1;
        for (index, line) in self.lines.iter().enumerate() {
            raw.push_str(line);
            if index < last {
                raw.push_str(if self.returns[index] { "\r\n" } else { "\n" });
            }
        }
        raw
    }

    /// Whether it is what `raw` says.
    pub fn is(&self, raw: &str) -> bool {
        self.raw() == raw
    }

    pub fn lines(&self) -> &[String] {
        &self.lines
    }

    pub fn is_empty(&self) -> bool {
        self.lines.len() == 1 && self.lines[0].is_empty()
    }

    pub fn caret(&self) -> Place {
        self.caret
    }

    /// What is selected, from its start to its end.
    pub fn selected(&self) -> Option<(Place, Place)> {
        let (from, to) = (self.anchor.min(self.caret), self.anchor.max(self.caret));
        (from != to).then_some((from, to))
    }

    /// Changes with the text.
    pub fn version(&self) -> u64 {
        self.version
    }

    /// Changes when the caret does something, that has to be seen.
    pub fn moved(&self) -> u64 {
        self.moved
    }

    /// The caret as near of that of `other` as it can be.
    pub fn at(mut self, other: &Code) -> Self {
        self.caret = self.fit(other.caret);
        self.anchor = self.fit(other.anchor);
        self
    }

    pub fn copied(&self) -> Option<String> {
        let (from, to) = self.selected()?;
        Some(self.slice(from, to).text())
    }

    fn end(&self) -> Place {
        let line = self.lines.len() - 1;
        Place { line, byte: self.lines[line].len() }
    }

    /// `place`, in the text and between two letters.
    fn fit(&self, place: Place) -> Place {
        let line = place.line.min(self.lines.len() - 1);
        let text = &self.lines[line];
        let mut byte = place.byte.min(text.len());
        while !text.is_char_boundary(byte) {
            byte -= 1;
        }
        Place { line, byte }
    }

    /// The text between two places, with the ends of its lines as they are.
    fn slice(&self, from: Place, to: Place) -> Piece {
        let piece = |line: usize| {
            let start = if line == from.line { from.byte } else { 0 };
            let end = if line == to.line { to.byte } else { self.lines[line].len() };
            self.lines[line][start..end].to_owned()
        };
        let mut returns = self.returns[from.line..=to.line].to_vec();
        returns[to.line - from.line] = false;
        Piece { lines: (from.line..=to.line).map(piece).collect(), returns }
    }

    /// Puts `piece` in the place of what is between two places; where it ends.
    fn splice(&mut self, from: Place, to: Place, piece: &Piece) -> (Place, Change) {
        let end = piece.end(from);
        let Piece { mut lines, mut returns } = piece.clone();
        let last = lines.len() - 1;
        lines[0].insert_str(0, &self.lines[from.line][..from.byte]);
        lines[last].push_str(&self.lines[to.line][to.byte..]);
        returns[last] = self.returns[to.line];
        self.lines.splice(from.line..=to.line, lines);
        self.returns.splice(from.line..=to.line, returns);
        self.version = next();
        (end, Change { line: from.line, out: to.line - from.line, into: last })
    }

    /// Changes the text in a way that can be undone.
    fn replace(&mut self, from: Place, to: Place, text: &str, typed: bool) -> Option<Change> {
        self.put_piece(from, to, Piece::new(text), typed, self.mark)
    }

    /// The same, with or without the mark at the start of the file.
    fn put_piece(
        &mut self,
        from: Place,
        to: Place,
        piece: Piece,
        typed: bool,
        mark: bool,
    ) -> Option<Change> {
        let out = self.slice(from, to);
        if out == piece && mark == self.mark {
            return None;
        }
        let marks = (std::mem::replace(&mut self.mark, mark), mark);
        let before = (self.anchor, self.caret);
        let (end, change) = self.splice(from, to, &piece);
        (self.anchor, self.caret) = (end, end);
        self.redo.clear();
        let goes_on = |step: &Step| {
            typed && step.typed && !self.apart
                // The words are undone one by one.
                && !(piece.lines[0].starts_with(char::is_whitespace) && !step.into.ends_in_space())
        };
        match self.undo.last_mut().filter(|step| goes_on(step)) {
            Some(step) if out.is_empty() && step.into.end(step.at) == from => {
                step.into.join(piece);
            }
            Some(step) if piece.is_empty() && step.into.is_empty() && to == step.at => {
                let after = std::mem::replace(&mut step.out, out);
                step.out.join(after);
                step.at = from;
            }
            _ => {
                if self.undo.len() == STEPS {
                    self.undo.remove(0);
                }
                self.undo.push(Step { at: from, out, into: piece, marks, before, typed });
            }
        }
        self.apart = false;
        Some(change)
    }

    /// Puts all of `raw` in the place of the text, as one more thing that can be undone.
    pub fn put(&mut self, raw: &str) -> Option<Change> {
        let caret = self.caret;
        let text = raw.strip_prefix(MARK).unwrap_or(raw);
        let change = self.put_piece(
            Place::default(),
            self.end(),
            Piece::new(text),
            false,
            raw.starts_with(MARK),
        );
        self.caret = self.fit(caret);
        self.anchor = self.caret;
        change
    }

    fn undo(&mut self) -> Option<Change> {
        let step = self.undo.pop()?;
        self.mark = step.marks.0;
        let end = step.into.end(step.at);
        let (_, change) = self.splice(step.at, end, &step.out);
        (self.anchor, self.caret) = step.before;
        self.redo.push(step);
        self.apart = true;
        Some(change)
    }

    fn redo(&mut self) -> Option<Change> {
        let step = self.redo.pop()?;
        self.mark = step.marks.1;
        let end = step.out.end(step.at);
        let (end, change) = self.splice(step.at, end, &step.into);
        (self.anchor, self.caret) = (end, end);
        self.undo.push(step);
        self.apart = true;
        Some(change)
    }

    /// `text` with the ends of line of the file, and without what would make it another kind of file.
    fn as_here(&self, text: &str) -> String {
        let text: String = text.replace("\r\n", "\n").replace('\r', "\n").replace('\0', "");
        let near = self.caret.line.min(self.returns.len().saturating_sub(2));
        if self.returns[near] { text.replace('\n', "\r\n") } else { text }
    }

    /// What a step to the right is in this file: a tab, or as many spaces as its first one has.
    fn step(&self) -> String {
        for line in self.lines.iter().take(1000) {
            let margin = margin(line);
            if line.starts_with('\t') {
                return "\t".into();
            }
            // One alone is that of a comment.
            if margin > 1 && margin < line.len() && line.starts_with(' ') {
                return " ".repeat(margin.min(8));
            }
        }
        "    ".into()
    }

    fn left(&self, from: Place, reach: Reach) -> Place {
        let before = &self.lines[from.line][..from.byte];
        let up = || match from.line {
            0 => from,
            line => Place { line: line - 1, byte: self.lines[line - 1].len() },
        };
        let byte = match reach {
            Reach::File => return Place::default(),
            Reach::Line => 0,
            _ if before.is_empty() => return up(),
            Reach::Letter => before.grapheme_indices(true).next_back().map_or(0, |(at, _)| at),
            Reach::Word => {
                let rest = before.trim_end_matches(|it| !is_word(it));
                // Only signs: over all of them.
                rest.trim_end_matches(is_word).len()
            }
        };
        Place { byte, ..from }
    }

    fn right(&self, from: Place, reach: Reach) -> Place {
        let line = &self.lines[from.line];
        let after = &line[from.byte..];
        let end = Place { byte: line.len(), ..from };
        let ahead = match reach {
            Reach::File => return self.end(),
            Reach::Line => return end,
            _ if after.is_empty() => {
                let is_last = from.line + 1 == self.lines.len();
                return if is_last { from } else { Place { line: from.line + 1, byte: 0 } };
            }
            Reach::Letter => after.graphemes(true).next().map_or(0, str::len),
            Reach::Word => {
                let rest = after.trim_start_matches(|it| !is_word(it));
                after.len() - rest.trim_start_matches(is_word).len()
            }
        };
        Place { byte: from.byte + ahead, ..from }
    }

    /// The word at `place`, or the signs or the space.
    fn word(&self, place: Place) -> (Place, Place) {
        let line = &self.lines[place.line];
        let kind = |letter: char| (is_word(letter), letter.is_whitespace());
        let Some(first) = line[place.byte..].chars().next().or(line.chars().next_back()) else {
            return (place, place);
        };
        let same = |letter| kind(letter) == kind(first);
        let start = line[..place.byte].trim_end_matches(same).len();
        let end = line.len() - line[place.byte..].trim_start_matches(same).len();
        (Place { byte: start, ..place }, Place { byte: end, ..place })
    }

    fn go(&mut self, to: Place, selects: bool) {
        self.caret = to;
        if !selects {
            self.anchor = to;
        }
        self.apart = true;
    }

    /// Moves the start of each selected line to the right, or to the left.
    fn shift(&mut self, right: bool) -> Option<Change> {
        let step = self.step();
        let (from, to) = self.selected().unwrap_or((self.caret, self.caret));
        // One that ends where a line starts does not have it.
        let last = if to.byte == 0 && to.line > from.line { to.line - 1 } else { to.line };
        let moved = |line: &str| -> isize {
            if right {
                return if line.is_empty() { 0 } else { step.len() as isize };
            }
            if line.starts_with('\t') {
                return -1;
            }
            let spaces = line.len() - line.trim_start_matches(' ').len();
            -(spaces.min(if step == "\t" { 4 } else { step.len() }) as isize)
        };
        let by: Vec<isize> = self.lines[from.line..=last].iter().map(|line| moved(line)).collect();
        let (anchor, caret) = (self.anchor, self.caret);
        let start = Place { line: from.line, byte: 0 };
        let end = Place { line: last, byte: self.lines[last].len() };
        let mut piece = self.slice(start, end);
        for (line, by) in piece.lines.iter_mut().zip(&by) {
            if *by > 0 {
                line.insert_str(0, &step);
            } else {
                line.drain(..by.unsigned_abs());
            }
        }
        let change = self.put_piece(start, end, piece, false, self.mark);
        let place = |it: Place| match by.get(it.line - from.line) {
            Some(by) if it.byte > 0 => Place { byte: it.byte.saturating_add_signed(*by), ..it },
            _ => it,
        };
        (self.anchor, self.caret) = (place(anchor), place(caret));
        change
    }

    /// Does `edit`; the lines that it changed, if it changed the text.
    pub fn edit(&mut self, edit: Edit) -> Option<Change> {
        self.moved = next();
        let (from, to) = self.selected().unwrap_or((self.caret, self.caret));
        let selected = from != to;
        match edit {
            Edit::Insert(text) => {
                let text = self.as_here(&text);
                let typed = text.graphemes(true).count() == 1 && !text.contains('\n');
                return self.replace(from, to, &text, typed);
            }
            Edit::Enter => {
                let line = &self.lines[from.line];
                let space = &line[..margin(line).min(from.byte)];
                let text = self.as_here(&format!("\n{space}"));
                return self.replace(from, to, &text, false);
            }
            Edit::Indent if from.line == to.line => {
                let step = self.step();
                let text = match step.as_str() {
                    "\t" => step,
                    // To where the next one is.
                    _ => {
                        let column = self.lines[from.line][..from.byte].graphemes(true).count();
                        " ".repeat(step.len() - column % step.len())
                    }
                };
                return self.replace(from, to, &text, false);
            }
            Edit::Indent => return self.shift(true),
            Edit::Outdent => return self.shift(false),
            Edit::Backspace(_) | Edit::Delete(_) if selected => {
                return self.replace(from, to, "", false);
            }
            Edit::Backspace(reach) => {
                let mut start = self.left(to, reach);
                if reach == Reach::Line && start == to {
                    start = self.left(to, Reach::Letter);
                }
                return self.replace(start, to, "", reach == Reach::Letter);
            }
            Edit::Delete(reach) => {
                let mut end = self.right(from, reach);
                if reach == Reach::Line && end == from {
                    end = self.right(from, Reach::Letter);
                }
                return self.replace(from, end, "", false);
            }
            // The arrows leave a selection by the side they point to.
            Edit::Left { reach: Reach::Letter, selects: false } if selected => self.go(from, false),
            Edit::Right { reach: Reach::Letter, selects: false } if selected => self.go(to, false),
            Edit::Left { reach, selects } => self.go(self.left(self.caret, reach), selects),
            Edit::Right { reach, selects } => self.go(self.right(self.caret, reach), selects),
            Edit::To { place, selects } => self.go(self.fit(place), selects),
            Edit::Word(place) => {
                let (from, to) = self.word(self.fit(place));
                self.go(from, false);
                self.go(to, true);
            }
            Edit::Line(place) => {
                let start = Place { line: self.fit(place).line, byte: 0 };
                let next = Place { line: start.line + 1, byte: 0 };
                self.go(start, false);
                self.go(if next.line < self.lines.len() { next } else { self.end() }, true);
            }
            Edit::All => {
                self.go(Place::default(), false);
                self.go(self.end(), true);
            }
            Edit::Undo => return self.undo(),
            Edit::Redo => return self.redo(),
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(line: usize, byte: usize) -> Place {
        Place { line, byte }
    }

    fn go(line: usize, byte: usize) -> Edit {
        Edit::To { place: at(line, byte), selects: false }
    }

    fn select(line: usize, byte: usize) -> Edit {
        Edit::To { place: at(line, byte), selects: true }
    }

    fn insert(text: &str) -> Edit {
        Edit::Insert(text.into())
    }

    /// `text` after `edits`, and where the caret is.
    fn after(text: &str, edits: &[Edit]) -> (String, Place) {
        let mut code = Code::new(text);
        for edit in edits {
            code.edit(edit.clone());
        }
        (code.raw(), code.caret())
    }

    #[test]
    fn s18_what_nobody_changed_is_given_back_as_it_was() {
        for text in [
            "", "\n", "a", "a\n", "a\r\nb\n\r\nc", "\u{feff}a\r\n", "\r", "a\r", "a\rb\n", "\n\n\r\n",
            "\u{feff}", "é\u{301}\n👩‍👩‍👧\n",
        ] {
            let mut code = Code::new(text);
            assert_eq!(code.raw(), text, "{text:?}");
            assert!(code.is(text));
            // Nor after it was all changed and undone.
            code.edit(Edit::All);
            code.edit(insert("other\nthing"));
            assert_eq!(code.lines().len(), 2);
            code.edit(Edit::Undo);
            assert_eq!(code.raw(), text, "{text:?}");
        }
    }

    #[test]
    fn s18_writes_and_deletes_letters_words_and_lines() {
        use Reach::{Letter, Line, Word};
        let text = "let one = two;\nend";
        assert_eq!(after(text, &[go(0, 4), insert("a")]), ("let aone = two;\nend".into(), at(0, 5)));
        assert_eq!(after(text, &[go(1, 0), Edit::Backspace(Letter)]).0, "let one = two;end");
        assert_eq!(after(text, &[go(0, 14), Edit::Delete(Letter)]).0, "let one = two;end");
        assert_eq!(after(text, &[go(0, 7), Edit::Backspace(Word)]).0, "let  = two;\nend");
        assert_eq!(after(text, &[go(0, 7), Edit::Delete(Word)]).0, "let one;\nend");
        assert_eq!(after(text, &[go(0, 7), Edit::Backspace(Line)]).0, " = two;\nend");
        assert_eq!(after(text, &[go(0, 7), Edit::Delete(Line)]).0, "let one\nend");
        assert_eq!(after(text, &[go(0, 4), select(1, 1), insert("x")]).0, "let xnd");
        assert_eq!(after(text, &[Edit::Backspace(Letter)]).0, text, "nothing before it");
        // A letter of many parts goes at once.
        assert_eq!(after("a👩‍👩‍👧", &[go(0, 99), Edit::Backspace(Letter)]).0, "a");
        // Never in the middle of a letter.
        assert_eq!(after("é", &[go(0, 1), insert("x")]).0, "xé");
    }

    #[test]
    fn s18_what_is_put_ends_its_lines_as_the_file() {
        assert_eq!(after("a\r\nb", &[go(1, 1), insert("1\n2\r\n3\r4")]).0, "a\r\nb1\r\n2\r\n3\r\n4");
        assert_eq!(after("a\nb", &[insert("1\r\n2\0")]).0, "1\n2a\nb");
        assert_eq!(after("a\r\nb", &[go(1, 1), Edit::Enter]).0, "a\r\nb\r\n");
    }

    #[test]
    fn s18_a_new_line_keeps_the_margin_and_tab_moves_the_lines() {
        assert_eq!(after("  a", &[go(0, 3), Edit::Enter]), ("  a\n  ".into(), at(1, 2)));
        assert_eq!(after("  a", &[go(0, 1), Edit::Enter]).0, " \n  a", "no more than there is");
        assert_eq!(after("a\n  b", &[go(0, 1), Edit::Indent]), ("a \n  b".into(), at(0, 2)));
        assert_eq!(after("a\n\tb", &[Edit::Indent]).0, "\ta\n\tb");
        let text = "a\n\n  b\nc";
        let both = [go(0, 1), select(3, 0), Edit::Indent];
        assert_eq!(after(text, &both), ("  a\n\n    b\nc".into(), at(3, 0)));
        let back = [&both[..], &[Edit::Outdent]].concat();
        assert_eq!(after(text, &back).0, text);
        assert_eq!(after(text, &[&back[..], &[Edit::Undo, Edit::Undo]].concat()).0, text);
        assert_eq!(after("  a", &[go(0, 3), Edit::Outdent]), ("a".into(), at(0, 1)));
    }

    #[test]
    fn s18_the_caret_goes_by_letters_words_and_ends() {
        use Reach::{File, Letter, Line, Word};
        let left = |reach| Edit::Left { reach, selects: false };
        let right = |reach| Edit::Right { reach, selects: false };
        let text = "fn a_b(c)\nend";
        let goes = |from: Edit, edit| after(text, &[from, edit]).1;
        assert_eq!(goes(go(1, 0), left(Letter)), at(0, 9));
        assert_eq!(goes(go(0, 9), right(Letter)), at(1, 0));
        assert_eq!(goes(go(0, 9), left(Word)), at(0, 7));
        assert_eq!(goes(go(0, 2), right(Word)), at(0, 6));
        assert_eq!(goes(go(0, 4), right(Line)), at(0, 9));
        assert_eq!(goes(go(0, 4), right(File)), at(1, 3));
        assert_eq!(goes(go(1, 3), left(File)), at(0, 0));
        assert_eq!(goes(go(1, 3), right(Letter)), at(1, 3));
        // Out of a selection, by its side.
        let selected = [go(0, 3), select(0, 6), left(Letter)];
        assert_eq!(after(text, &selected).1, at(0, 3));

        let mut code = Code::new(text);
        code.edit(Edit::Word(at(0, 4)));
        assert_eq!(code.copied().as_deref(), Some("a_b"));
        code.edit(Edit::Line(at(0, 4)));
        assert_eq!(code.copied().as_deref(), Some("fn a_b(c)\n"));
        code.edit(Edit::All);
        assert_eq!(code.copied().as_deref(), Some(text));
    }

    #[test]
    fn s18_undoes_word_by_word_and_does_it_again() {
        let mut code = Code::new("");
        for letter in "one two".chars() {
            code.edit(insert(&letter.to_string()));
        }
        code.edit(Edit::Undo);
        assert_eq!(code.raw(), "one");
        code.edit(Edit::Undo);
        assert_eq!(code.raw(), "");
        assert_eq!(code.edit(Edit::Undo), None);
        code.edit(Edit::Redo);
        code.edit(Edit::Redo);
        assert_eq!((code.raw().as_str(), code.caret()), ("one two", at(0, 7)));
        for _ in 0..3 {
            code.edit(Edit::Backspace(Reach::Letter));
        }
        code.edit(Edit::Undo);
        assert_eq!(code.raw(), "one two", "what was deleted together");
        // Something new: what was undone is not there any more.
        code.edit(insert("!"));
        assert_eq!(code.edit(Edit::Redo), None);
        // After the caret goes elsewhere it is another thing.
        code.edit(go(0, 0));
        code.edit(go(0, 8));
        code.edit(insert("?"));
        code.edit(Edit::Undo);
        assert_eq!(code.raw(), "one two!");
    }

    #[test]
    fn s18_another_text_is_put_whole_and_can_be_undone() {
        let mut code = Code::new("a\nb\nc");
        code.edit(go(2, 1));
        assert_eq!(code.put("a\nx"), Some(Change { line: 0, out: 2, into: 1 }));
        assert_eq!((code.raw().as_str(), code.caret()), ("a\nx", at(1, 1)));
        assert_eq!(code.put("a\nx"), None);
        code.edit(Edit::Undo);
        assert_eq!((code.raw().as_str(), code.caret()), ("a\nb\nc", at(2, 1)));
    }

    /// A `\r` alone is a letter: what comes after it does not make it the end of a line.
    #[test]
    fn s18_a_lone_return_stays_as_it_is() {
        let mut code = Code::new("a\rb");
        for edit in [go(0, 2), Edit::Enter, Edit::All, insert("x"), Edit::Undo, Edit::Undo] {
            code.edit(edit);
        }
        assert_eq!(code.raw(), "a\rb");
        code.edit(Edit::Redo);
        assert_eq!((code.raw().as_str(), code.lines().len()), ("a\r\nb", 2));

        // Any changes, all undone and done again.
        let mut seed = 7_usize;
        let mut any = |below: usize| {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            (seed >> 33) % below
        };
        for text in ["a\rb", "\r\r\n\r", "a\r\nb\rc\n", "\u{feff}\ré\n\n"] {
            for _ in 0..300 {
                let mut code = Code::new(text);
                for _ in 0..12 {
                    let place = at(any(4), any(4));
                    code.edit(Edit::To { place, selects: any(2) == 0 });
                    code.edit(match any(8) {
                        0 => Edit::Enter,
                        1 => insert("x\ny"),
                        2 => Edit::Backspace(Reach::Letter),
                        3 => Edit::Delete(Reach::Letter),
                        4 => Edit::Indent,
                        5 => Edit::Undo,
                        6 => Edit::Redo,
                        _ => insert("z"),
                    });
                }
                while code.edit(Edit::Redo).is_some() {}
                let last = code.raw();
                while code.edit(Edit::Undo).is_some() {}
                assert_eq!(code.raw(), text);
                while code.edit(Edit::Redo).is_some() {}
                assert_eq!(code.raw(), last);
            }
        }
    }

    #[test]
    fn s18_the_mark_at_the_start_is_that_of_the_text_that_is_put() {
        for (old, new) in [("a", "\u{feff}a"), ("\u{feff}a\n", "b"), ("\u{feff}a", "a")] {
            let mut code = Code::new(old);
            assert!(code.put(new).is_some());
            assert_eq!(code.raw(), new);
            code.edit(Edit::Undo);
            assert_eq!(code.raw(), old);
            code.edit(Edit::Redo);
            assert_eq!(code.raw(), new);
        }
    }
}
