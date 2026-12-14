//! A shell session: the PTY, the emulator and the grid, without any GUI.
//! The app drives it from the UI thread; tests drive it headless.

use crate::keys;
use crate::pty::{Pty, PtyEvent};
use crate::term::{Grid, Term};

pub struct Session {
    term: Term,
    grid: Grid,
    /// `None` when the shell failed to start; the error is on screen.
    pty: Option<Pty>,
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
        let term = Term::new(cols, rows).expect("libghostty-vt terminal");
        let mut session = Session {
            term,
            grid: Grid::default(),
            pty: None,
            key_event: ghostty_vt::key::Event::new().expect("libghostty-vt key event"),
        };
        match Pty::spawn(program, args, cols, rows, on_event) {
            Ok(pty) => session.pty = Some(pty),
            Err(err) => {
                session.term.feed(err.to_string().as_bytes());
            }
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

    /// Encodes a key event and sends it to the shell.
    pub fn send_key(&mut self, event: &iced::keyboard::Event) {
        let bytes = self.encode_key(event);
        if !bytes.is_empty() {
            self.input(&bytes);
        }
    }

    fn sync(&mut self) {
        // The render state only fails on allocation failure.
        let _ = self.term.sync(&mut self.grid);
    }
}
