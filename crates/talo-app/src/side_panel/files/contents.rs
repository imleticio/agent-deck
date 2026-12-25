//! What an open file says, and the colors of its lines.

use std::ops::Range;
use std::sync::atomic::{AtomicBool, Ordering};

use iced::Color;
use iced::advanced::text::Highlighter as _;
use iced::highlighter::{Highlighter, Settings, Theme};

use super::code::Change;

/// The longest line that is edited, and what is drawn of one that is only read: one of a packed file may
/// have a million.
const LONGEST: usize = 5000;
/// Longer lines are left plain: finding their colors takes too long.
const COLORED: usize = 2000;

/// The text of a file, as it is in it.
pub struct Text {
    pub(super) raw: String,
}

impl std::fmt::Debug for Text {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Text({} bytes)", self.raw.len())
    }
}

impl Text {
    pub(super) fn new(raw: String) -> Self {
        Self { raw }
    }

    /// Why it can be read but not changed.
    pub(super) fn is_fixed(&self) -> Option<&'static str> {
        // It is in the place of bytes that are not text, and they would be lost.
        if self.raw.contains('\u{fffd}') {
            return Some(NOT_UTF8);
        }
        self.raw.split('\n').any(|line| line.len() > LONGEST).then_some(LONG_LINES)
    }
}

pub const NOT_UTF8: &str = "Read only: it is not UTF-8";
pub const LONG_LINES: &str = "Read only: its lines are too long";

/// `text` with what is not drawn of the lines that are too long left out.
pub(super) fn cut(text: &str) -> String {
    let mut lines = Vec::new();
    for line in text.split('\n') {
        match line.char_indices().nth(LONGEST) {
            Some((end, _)) => lines.push(format!("{}…", &line[..end])),
            None => lines.push(line.to_owned()),
        }
    }
    lines.join("\n")
}

/// The parts of each line that have a color of their own.
#[derive(Clone)]
pub struct Colors(Vec<Vec<(Range<usize>, Color)>>);

impl std::fmt::Debug for Colors {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Colors({} lines)", self.0.len())
    }
}

impl Colors {
    pub(super) fn of(&self, line: usize) -> &[(Range<usize>, Color)] {
        self.0.get(line).map_or(&[], Vec::as_slice)
    }

    /// Those of the lines that did not change stay with them, until it has all its own.
    pub(super) fn follow(&mut self, change: Change) {
        let start = (change.line + 1).min(self.0.len());
        let end = (start + change.out).min(self.0.len());
        self.0.splice(start..end, std::iter::repeat_n(Vec::new(), change.into));
    }
}

/// The colors of `lines`, of the file `name`; `None` if it is stopped before the end. Slow.
pub(super) fn color(lines: &[String], name: &str, dark: bool, stopped: &AtomicBool) -> Option<Colors> {
    // Those of the code in a reply.
    let theme = if dark { Theme::Base16Ocean } else { Theme::InspiredGitHub };
    let token = language(name, lines.first().map_or("", String::as_str)).to_owned();
    let mut highlighter = Highlighter::new(&Settings { theme, token });
    let mut colored = Vec::with_capacity(lines.len());
    for line in lines {
        if stopped.load(Ordering::Relaxed) {
            return None;
        }
        if line.len() > COLORED {
            colored.push(Vec::new());
            continue;
        }
        let parts = highlighter.highlight_line(line);
        colored.push(parts.filter_map(|(part, look)| Some((part, look.color()?))).collect());
    }
    Some(Colors(colored))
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn s18_what_would_be_lost_can_not_be_changed() {
        let fixed = |raw: &str| Text::new(raw.into()).is_fixed();
        assert_eq!(fixed("a\n日本\n"), None);
        assert_eq!(fixed("caf\u{fffd}"), Some(NOT_UTF8));
        assert_eq!(fixed(&"a".repeat(1_000_000)), Some(LONG_LINES));
        let packed = format!("a\n{}\n", "é".repeat(LONGEST + 1));
        assert_eq!(cut(&packed), format!("a\n{}…\n", "é".repeat(LONGEST)));
    }

    #[test]
    fn s5_the_colors_are_of_each_line_and_can_be_stopped() {
        let lines = ["fn main() {", "    let a = \"ñ\"; // é", "}"].map(String::from);
        let going = AtomicBool::new(false);
        let mut colors = color(&lines, "main.rs", true, &going).unwrap();
        let of = |colors: &Colors, line: usize| colors.of(line).to_vec();
        let second = of(&colors, 1);
        assert!(second.iter().any(|(_, color)| *color != second[0].1), "{second:?}");
        assert!(second.iter().all(|(part, _)| lines[1].get(part.clone()).is_some()));
        assert!(color(&lines, "main.rs", true, &AtomicBool::new(true)).is_none());
        assert!(colors.of(9).is_empty());

        // Two more lines after the first one: the others go down with their colors.
        let last = of(&colors, 2);
        colors.follow(Change { line: 0, out: 0, into: 2 });
        assert_eq!((of(&colors, 3), of(&colors, 4)), (second.clone(), last));
        assert!(colors.of(1).is_empty());
        colors.follow(Change { line: 0, out: 2, into: 0 });
        assert_eq!(of(&colors, 1), second);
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
