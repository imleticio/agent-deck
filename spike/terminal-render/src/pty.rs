//! The shell process in a PTY (`portable-pty`). Output is read on its own
//! thread and handed to a callback, so the UI thread never blocks on it.

use std::io::{self, Read, Write};
use std::path::Path;

use portable_pty::{Child, CommandBuilder, MasterPty, PtySize, native_pty_system};

/// What the reader thread reports.
#[derive(Debug, Clone)]
pub enum PtyEvent {
    /// Bytes the shell wrote.
    Output(Vec<u8>),
    /// The shell side closed (the shell exited).
    Closed,
}

/// The shell could not be started. Shown on screen as is (S10).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShellError {
    pub shell: String,
    pub reason: String,
}

impl std::fmt::Display for ShellError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "No se pudo iniciar la shell: {}: {}", self.shell, self.reason)
    }
}

pub struct Pty {
    // Dropping the master closes the PTY.
    master: Box<dyn MasterPty + Send>,
    writer: Box<dyn Write + Send>,
    child: Box<dyn Child + Send + Sync>,
}

/// The user's shell: `$SHELL`, or `/bin/sh` when it is unset.
pub fn user_shell() -> String {
    std::env::var("SHELL").unwrap_or_else(|_| "/bin/sh".to_string())
}

impl Pty {
    /// Spawns `program args…` in a new PTY of `cols`×`rows` and starts the
    /// reader thread, which calls `on_event` for every chunk of output and
    /// once with [`PtyEvent::Closed`] at the end.
    pub fn spawn(
        program: &str,
        args: &[&str],
        cols: u16,
        rows: u16,
        mut on_event: impl FnMut(PtyEvent) + Send + 'static,
    ) -> Result<Pty, ShellError> {
        let fail = |reason: String| ShellError {
            shell: program.to_string(),
            reason,
        };
        // Check a path ourselves so the reason is the OS one
        // ("No such file or directory"); portable-pty wraps it in its own text.
        if program.contains('/') {
            if let Err(err) = std::fs::metadata(Path::new(program)) {
                return Err(fail(os_reason(&err)));
            }
        }

        let pair = native_pty_system()
            .openpty(PtySize {
                rows,
                cols,
                pixel_width: 0,
                pixel_height: 0,
            })
            .map_err(|e| fail(format!("{e:#}")))?;

        let mut cmd = CommandBuilder::new(program);
        cmd.args(args);
        // xterm-ghostty is not in this machine's terminfo database
        // (`infocmp xterm-ghostty` fails outside Ghostty.app), so advertise
        // xterm-256color: its key caps (kcuu1=\EOA with smkx…) match what
        // libghostty-vt's encoder sends in each mode, and it has 256 colors.
        cmd.env("TERM", "xterm-256color");

        let child = pair.slave.spawn_command(cmd).map_err(|e| fail(format!("{e:#}")))?;
        // Only the child keeps the slave open, so reads end when it exits.
        drop(pair.slave);

        let mut reader = pair.master.try_clone_reader().map_err(|e| fail(format!("{e:#}")))?;
        let writer = pair.master.take_writer().map_err(|e| fail(format!("{e:#}")))?;

        std::thread::Builder::new()
            .name("pty-reader".into())
            .spawn(move || {
                let mut buf = vec![0u8; 64 * 1024];
                loop {
                    match reader.read(&mut buf) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => on_event(PtyEvent::Output(buf[..n].to_vec())),
                    }
                }
                on_event(PtyEvent::Closed);
            })
            .map_err(|e| fail(os_reason(&e)))?;

        Ok(Pty {
            master: pair.master,
            writer,
            child,
        })
    }

    /// Sets the kernel's window size; the shell gets SIGWINCH (S5).
    pub fn resize(&self, cols: u16, rows: u16, pixel_width: u16, pixel_height: u16) -> io::Result<()> {
        self.master
            .resize(PtySize {
                rows,
                cols,
                pixel_width,
                pixel_height,
            })
            .map_err(|e| io::Error::other(format!("{e:#}")))
    }

    /// Sends bytes to the shell (keyboard input, terminal replies).
    pub fn write(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.writer.write_all(bytes)?;
        self.writer.flush()
    }
}

impl Drop for Pty {
    fn drop(&mut self) {
        let _ = self.child.kill();
    }
}

/// The OS text of an I/O error without Rust's " (os error N)" suffix.
fn os_reason(err: &io::Error) -> String {
    let text = err.to_string();
    match text.rfind(" (os error ") {
        Some(i) => text[..i].to_string(),
        None => text,
    }
}
