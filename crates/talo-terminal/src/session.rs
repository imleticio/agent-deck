//! A shell session: the PTY, the emulator and the grid, without any GUI.
//! The app drives it from the UI thread; tests drive it headless.

use std::path::{Path, PathBuf};

use crate::config::Config;
use crate::keys;
use crate::paste::PastedText;
use crate::pointer::{MouseInput, Surface};
use crate::pty::{Environment, Pty, PtyEvent, Stopper};
use crate::term::{Grid, Term, WheelTarget};
use ghostty_vt::key::{Action, Key, Mods};
use ghostty_vt::terminal::ScrollViewport;
use iced::Point;

pub struct Session {
    term: Term,
    grid: Grid,
    /// `None` when the shell failed to start; the error is on screen.
    pty: Option<Pty>,
    /// The shell exited with this code.
    ended: Option<u32>,
    /// Reused for every key event.
    key_event: ghostty_vt::key::Event,
}

impl Session {
    /// Starts `program args…` in a `cols`×`rows` terminal. PTY output is
    /// delivered to `on_event` from the reader thread; pass it back with
    /// [`Session::on_output`]. If the shell cannot start, the error message
    /// is written to the screen instead (S10).
    pub fn start(
        program: &str,
        args: &[&str],
        cols: u16,
        rows: u16,
        on_event: impl FnMut(PtyEvent) + Send + 'static,
    ) -> Session {
        Session::start_with_config(program, args, cols, rows, &Config::default(), on_event)
    }

    /// [`Session::start`] with the colors of `config` (S12).
    pub fn start_with_config(
        program: &str,
        args: &[&str],
        cols: u16,
        rows: u16,
        config: &Config,
        on_event: impl FnMut(PtyEvent) + Send + 'static,
    ) -> Session {
        Session::start_in(program, args, None, &Environment::default(), cols, rows, config, on_event)
    }

    /// [`Session::start_with_config`] in the directory `cwd`; `None` is
    /// `$HOME`, and a leading `~` is `$HOME`. If `cwd` is not a directory
    /// the shell does not start and `The folder does not exist: <cwd>` (the
    /// path as given) is written to the screen instead.
    pub fn start_in(
        program: &str,
        args: &[&str],
        cwd: Option<&Path>,
        environment: &Environment,
        cols: u16,
        rows: u16,
        config: &Config,
        on_event: impl FnMut(PtyEvent) + Send + 'static,
    ) -> Session {
        let term = Term::with_config(cols, rows, config).expect("libghostty-vt terminal");
        let mut session = Session {
            term,
            grid: Grid::default(),
            pty: None,
            ended: None,
            key_event: ghostty_vt::key::Event::new().expect("libghostty-vt key event"),
        };
        let dir = cwd.map(expand_home);
        match (cwd, &dir) {
            (Some(given), Some(dir)) if !dir.is_dir() => {
                let message = format!("The folder does not exist: {}", given.display());
                session.term.feed(message.as_bytes());
            }
            _ => match Pty::spawn_in(program, args, dir.as_deref(), environment, cols, rows, on_event) {
                Ok(pty) => session.pty = Some(pty),
                Err(err) => {
                    session.term.feed(err.to_string().as_bytes());
                }
            },
        }
        session.sync();
        session
    }

    pub fn grid(&self) -> &Grid {
        &self.grid
    }

    /// Feeds shell output to the emulator, answers its queries and
    /// refreshes the grid.
    pub fn on_output(&mut self, bytes: &[u8]) {
        let reply = self.term.feed(bytes);
        if !reply.is_empty() {
            self.input(&reply);
        }
        self.sync();
    }

    /// Sends bytes to the shell. Ignored when there is no shell.
    pub fn input(&mut self, bytes: &[u8]) {
        if let Some(pty) = &mut self.pty {
            // A write error means the shell is gone; the reader thread
            // reports that as `PtyEvent::Closed`.
            let _ = pty.write(bytes);
        }
    }

    /// The bytes libghostty-vt's key encoder produces for an iced key
    /// event in the terminal's current modes (S3).
    pub fn encode_key(&mut self, event: &iced::keyboard::Event) -> Vec<u8> {
        if !keys::to_ghostty(event, &mut self.key_event) {
            return Vec::new();
        }
        self.term.encode_key(&self.key_event)
    }

    /// Encodes a key event and sends it to the shell. A key that sends
    /// something brings the viewport back to the bottom, like Ghostty's
    /// default `scroll-to-bottom = keystroke` (S8).
    pub fn send_key(&mut self, event: &iced::keyboard::Event) {
        let bytes = self.encode_key(event);
        if !bytes.is_empty() {
            if keys::is_typing(event) {
                self.term.clear_selection();
            }
            self.scroll(ScrollViewport::Bottom);
            self.input(&bytes);
        }
    }

    /// Resizes the emulator (reflow) and the PTY (S5). Cell sizes are in
    /// physical pixels.
    pub fn resize(&mut self, cols: u16, rows: u16, cell_width: u32, cell_height: u32) {
        // Only fails on allocation failure; the old size stays then.
        let _ = self.term.resize(cols, rows, cell_width, cell_height);
        if let Some(pty) = &self.pty {
            let px = |cells: u16, cell: u32| (cells as u32 * cell).min(u16::MAX as u32) as u16;
            // A failure means the shell is gone; the reader reports it.
            let _ = pty.resize(cols, rows, px(cols, cell_width), px(rows, cell_height));
        }
        self.sync();
    }

    /// Moves the viewport through the scrollback (S8).
    pub fn scroll(&mut self, scroll: ScrollViewport) {
        self.term.scroll(scroll);
        self.sync();
    }

    /// The shell exited with `code`: nothing is sent any more, whatever modes it left on.
    pub fn end(&mut self, code: u32) {
        self.ended = Some(code);
    }

    /// What the shell exited with, once it did.
    pub fn exit_code(&self) -> Option<u32> {
        self.ended
    }

    /// The shell could not start; why is on screen.
    pub fn failed_to_start(&self) -> bool {
        self.pty.is_none()
    }

    /// The program that the shell waits for, as [`Pty::program_in_front`].
    pub fn program_in_front(&self) -> Option<String> {
        self.pty.as_ref()?.program_in_front()
    }

    /// What ends its program from another thread.
    pub fn stopper(&self) -> Option<Stopper> {
        Some(self.pty.as_ref()?.stopper())
    }

    /// The title a program gave the terminal (OSC 0 or 2), if it has one.
    pub fn title(&self) -> Option<String> {
        self.term.title()
    }

    /// The shell started and has not exited.
    pub fn is_live(&self) -> bool {
        self.pty.is_some() && self.ended.is_none()
    }

    /// Whether pasting `text` could run a command by itself: it has a line break and the program
    /// has no bracketed paste.
    pub fn paste_is_risky(&self, text: &PastedText) -> bool {
        text.has_line_break() && !self.term.bracketed_paste()
    }

    /// Sends `text` in one piece, between brackets if the program has bracketed paste. Like
    /// typing, it removes the selection and goes to the bottom.
    pub fn paste(&mut self, text: &PastedText) {
        let bytes = text.encode(self.term.bracketed_paste());
        if self.is_live() && !bytes.is_empty() {
            self.term.clear_selection();
            self.scroll(ScrollViewport::Bottom);
            self.input(&bytes);
        }
    }

    /// Selects, or sends the event to a program that asked for the mouse.
    pub fn mouse(&mut self, input: &MouseInput, surface: &Surface) {
        let bytes = self.term.mouse(input, surface, self.is_live());
        if !bytes.is_empty() {
            self.input(&bytes);
        }
        self.sync();
    }

    pub fn wheel_target(&self) -> WheelTarget {
        if self.is_live() {
            self.term.wheel_target()
        } else {
            WheelTarget::Scrollback
        }
    }

    /// Sends `notches` wheel steps (negative: up) to a program with the mouse.
    pub fn mouse_wheel(&mut self, notches: isize, input: &MouseInput, surface: &Surface) {
        let bytes = self.term.mouse_wheel(notches, input, surface);
        self.input(&bytes);
    }

    /// Presses the up (negative) or down arrow `count` times.
    pub fn arrows(&mut self, count: isize) {
        let key = if count < 0 { Key::ArrowUp } else { Key::ArrowDown };
        self.key_event
            .set_action(Action::Press)
            .set_key(key)
            .set_mods(Mods::empty())
            .set_consumed_mods(Mods::empty())
            .set_utf8(None::<&str>)
            .set_unshifted_codepoint('\0');
        let bytes = self.term.encode_key(&self.key_event).repeat(count.unsigned_abs());
        self.input(&bytes);
    }

    /// Scrolls one row while a selection is dragged past the top or bottom edge.
    pub fn autoscroll(&mut self, at: Point, surface: &Surface) {
        self.term.autoscroll(at, surface);
        self.sync();
    }

    /// The left button is making a selection.
    pub fn is_selecting(&self) -> bool {
        self.term.is_selecting()
    }

    /// The program wants every mouse move, also without a button.
    pub fn tracks_hover(&self) -> bool {
        self.is_live() && self.term.tracks_hover()
    }

    /// The selected text as it goes to the clipboard; `None` when nothing is selected.
    pub fn selected_text(&self) -> Option<String> {
        self.term.selected_text()
    }

    fn sync(&mut self) {
        // The render state only fails on allocation failure.
        let _ = self.term.sync(&mut self.grid);
    }
}

/// `~` and `~/…` with `$HOME` in place of the `~`; any other path as is
/// (`~user` is not expanded, nor is `~` when `$HOME` is unset).
fn expand_home(path: &Path) -> PathBuf {
    let home = std::env::var_os("HOME");
    match (path.strip_prefix("~"), home) {
        (Ok(rest), Some(home)) => PathBuf::from(home).join(rest),
        _ => path.to_path_buf(),
    }
}
