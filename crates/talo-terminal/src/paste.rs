//! Text from the clipboard on its way to the program (HU #45). Pasted text can run commands, so
//! it loses its control characters here, and several lines wait for the user's answer when the
//! program has no bracketed paste. The encoding is libghostty-vt's.

use ghostty_vt::paste;

/// Clipboard text safe to encode: line breaks are `\n`, and every other control character but tab
/// is a space. libghostty-vt's encoder does the same only with some of them: it lets through, for
/// example, Ctrl+O, which runs the line in a shell, and the 8-bit forms of the escape sequences.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PastedText(String);

impl PastedText {
    pub fn new(clipboard: &str) -> PastedText {
        let text = clipboard.replace("\r\n", "\n").replace('\r', "\n");
        let clean = |c: char| {
            if c.is_control() && !matches!(c, '\n' | '\t') {
                ' '
            } else {
                c
            }
        };
        PastedText(text.chars().map(clean).collect())
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// How many lines it has; a line break at the end does not start another.
    pub fn lines(&self) -> usize {
        self.0.lines().count()
    }

    /// Whether it could run a command in a program without bracketed paste.
    pub fn has_line_break(&self) -> bool {
        !paste::is_safe(&self.0)
    }

    /// The bytes for a program with or without bracketed paste (mode 2004).
    pub fn encode(&self, bracketed: bool) -> Vec<u8> {
        const BRACKETS: usize = "\x1b[200~\x1b[201~".len();
        let mut text = self.0.clone().into_bytes();
        let mut bytes = vec![0; text.len() + BRACKETS];
        // It only fails without space, and there is enough: send nothing then.
        let written = paste::encode(&mut text, bracketed, &mut bytes).unwrap_or(0);
        bytes.truncate(written);
        bytes
    }
}
