//! The text of an open file, as [`code_view`](crate::code_view) draws it.

use std::ops::Range;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use iced::Color;
use iced::advanced::text::Highlighter as _;
use iced::highlighter::{Highlighter, Settings, Theme};

use crate::code_view::{Line, Lines};

/// The characters of a line that are drawn: one of a packed file may have a million.
const LONGEST: usize = 5000;
/// Longer lines are left plain: finding their colors takes too long.
const COLORED: usize = 2000;
const TAB: usize = 4;

pub struct Text {
    /// As it is in the file: what is copied.
    pub(super) raw: String,
    /// As they are drawn.
    lines: Vec<String>,
    /// The characters of the longest one.
    longest: usize,
}

impl std::fmt::Debug for Text {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Text({} lines)", self.lines.len())
    }
}

impl Text {
    pub(super) fn new(raw: String) -> Self {
        let text = raw.strip_prefix('\u{feff}').unwrap_or(&raw);
        let lines: Vec<String> = text.lines().map(drawn).collect();
        let longest = lines.iter().map(|line| width(line)).max().unwrap_or(0);
        Self { raw, lines, longest }
    }

    pub(super) fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }
}

/// How many characters wide a line is: some letters take the room of two.
fn width(line: &str) -> usize {
    line.chars().map(|letter| if letter < '\u{1100}' { 1 } else { 2 }).sum()
}

/// A line of a file without what would break it or not be seen.
fn drawn(line: &str) -> String {
    let mut text = String::with_capacity(line.len());
    let mut at = 0;
    for letter in line.chars() {
        if at >= LONGEST {
            text.push('…');
            break;
        }
        if letter == '\t' {
            let spaces = TAB - at % TAB;
            text.extend(std::iter::repeat_n(' ', spaces));
            at += spaces;
            continue;
        }
        let breaks = letter.is_control() || matches!(letter, '\u{2028}' | '\u{2029}');
        text.push(if breaks { ' ' } else { letter });
        at += 1;
    }
    text
}

/// The parts of each line that have a color of their own.
pub struct Colors(Vec<Vec<(Range<usize>, Color)>>);

impl std::fmt::Debug for Colors {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Colors({} lines)", self.0.len())
    }
}

/// The colors of `text`, of the file `name`; `None` if it is stopped before the end. Slow.
pub(super) fn color(text: &Text, name: &str, dark: bool, stopped: &AtomicBool) -> Option<Colors> {
    // Those of the code in a reply.
    let theme = if dark { Theme::Base16Ocean } else { Theme::InspiredGitHub };
    let token = language(name, text.lines.first().map_or("", String::as_str)).to_owned();
    let mut highlighter = Highlighter::new(&Settings { theme, token });
    let mut lines = Vec::with_capacity(text.lines.len());
    for line in &text.lines {
        if stopped.load(Ordering::Relaxed) {
            return None;
        }
        if line.len() > COLORED {
            lines.push(Vec::new());
            continue;
        }
        let parts = highlighter.highlight_line(line);
        lines.push(parts.filter_map(|(part, look)| Some((part, look.color()?))).collect());
    }
    Some(Colors(lines))
}

/// How the highlighter knows the language of the file `name`, that starts with the line `first`.
fn language<'a>(name: &'a str, first: &str) -> &'a str {
    match name {
        "Cargo.lock" | "poetry.lock" | "uv.lock" => return "toml",
        ".zshrc" | ".zprofile" | ".zshenv" | ".envrc" | ".env" => return "sh",
        _ => {}
    }
    match name.rsplit_once('.') {
        Some((_, "mjs" | "cjs")) => "js",
        Some((_, "mts" | "cts")) => "ts",
        Some((_, "jsonc" | "webmanifest" | "resolved")) => "json",
        Some((_, "plist" | "svg" | "entitlements")) => "xml",
        Some((start, end)) if !start.is_empty() => end,
        _ if first.starts_with("#!") => {
            let runs = |program| first.contains(program);
            match () {
                () if runs("python") => "py",
                () if runs("node") => "js",
                () if runs("ruby") => "rb",
                () if runs("perl") => "pl",
                () => "sh",
            }
        }
        _ => name,
    }
}

/// `text` for a [`code_view`](crate::code_view::code_view): numbered, and plain until it has colors.
pub(super) struct Numbered {
    pub(super) text: Arc<Text>,
    pub(super) colors: Option<Arc<Colors>>,
    pub(super) plain: Color,
    pub(super) version: u64,
}

impl Lines for Numbered {
    fn count(&self) -> usize {
        self.text.lines.len()
    }

    fn line(&self, index: usize) -> Line {
        let line = &self.text.lines[index];
        let colored = self.colors.as_ref().and_then(|colors| colors.0.get(index));
        let mut parts = Vec::new();
        let mut end = 0;
        for (part, color) in colored.into_iter().flatten() {
            if part.start > end {
                parts.push((line[end..part.start].to_owned(), self.plain));
            }
            parts.push((line[part.clone()].to_owned(), *color));
            end = part.end;
        }
        if end < line.len() {
            parts.push((line[end..].to_owned(), self.plain));
        }
        Line { columns: vec![(index + 1).to_string()], text: parts, ..Line::default() }
    }

    fn columns(&self) -> Vec<usize> {
        // As wide in a short file, so that the text does not start too near the edge.
        vec![self.count().to_string().len().max(3)]
    }

    fn longest(&self) -> usize {
        self.text.longest
    }

    fn version(&self) -> u64 {
        self.version * 2 + u64::from(self.colors.is_some())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn s5_the_lines_are_drawn_whole_and_without_what_breaks_them() {
        let text = Text::new("\u{feff}a\tb\r\n\u{1b}[0m\u{2028}x\n日本\n".into());
        assert_eq!(text.lines, ["a   b", " [0m x", "日本"]);
        assert_eq!(text.longest, 6);
        assert!(Text::new(String::new()).is_empty());
        let packed = Text::new("a".repeat(1_000_000));
        assert_eq!((packed.lines.len(), packed.longest), (1, LONGEST + 2));
    }

    #[test]
    fn s5_the_colors_cover_the_text_and_can_be_stopped() {
        let text = Arc::new(Text::new("fn main() {\n    let a = \"ñ\"; // é\n}\n".into()));
        let going = AtomicBool::new(false);
        let colors = color(&text, "main.rs", true, &going).unwrap();
        let numbered = Numbered {
            text: text.clone(),
            colors: Some(Arc::new(colors)),
            plain: Color::WHITE,
            version: 1,
        };
        for index in 0..3 {
            let line = numbered.line(index);
            let whole: String = line.text.iter().map(|(part, _)| part.as_str()).collect();
            assert_eq!(whole, text.lines[index]);
            assert_eq!(line.columns, [(index + 1).to_string()]);
        }
        let colors: Vec<_> = numbered.line(1).text.iter().map(|(_, color)| *color).collect();
        assert!(colors.iter().any(|color| *color != colors[0]), "{colors:?}");
        assert!(color(&text, "main.rs", true, &AtomicBool::new(true)).is_none());
    }

    #[test]
    fn s5_the_language_is_that_of_the_name_or_of_the_first_line() {
        for (name, first, wanted) in [
            ("main.rs", "", "rs"),
            ("Makefile", "", "Makefile"),
            ("Cargo.lock", "", "toml"),
            ("run", "#!/usr/bin/env python3", "py"),
            ("run", "#!/bin/zsh", "sh"),
            (".gitignore", "", ".gitignore"),
        ] {
            assert_eq!(language(name, first), wanted, "{name}");
        }
    }
}
