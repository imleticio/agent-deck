//! One window with one terminal at full size: the HU #1 spike
//! (`spike/terminal-render`) rebuilt on the `talo-terminal` API (S4).
//!
//! ```sh
//! cargo run -p talo-terminal --example standalone
//! cargo run -p talo-terminal --example standalone -- --print-config
//! ```
//!
//! The config comes from Ghostty's files with the `[terminal]` overrides of
//! `~/.config/agent-deck/config.toml`. `--print-config` prints the effective
//! values and the file each one came from, then exits without a window.
//! Config warnings go to stderr and on screen. The window closes when the
//! shell exits.
//!
//! `TALO_TERMINAL_RUN='<command>'` types `<command>` into the shell at
//! startup, for scripted measurements (the spike's `TERMINAL_RENDER_RUN`).

use iced::{Element, Size, Task};
use talo_terminal::config::{self, Paths};
use talo_terminal::render::Fonts;
use talo_terminal::{Event, SessionOptions, TerminalSession, terminal_view};

/// The first window fits this grid at scale 1, like the spike.
const COLS: u16 = 80;
const ROWS: u16 = 24;

const RUN_ENV: &str = "TALO_TERMINAL_RUN";

fn main() -> iced::Result {
    let config = config::load(&Paths::from_env());
    for warning in &config.warnings {
        eprintln!("{warning}");
    }
    if std::env::args().skip(1).any(|arg| arg == "--print-config") {
        print!("{}", config.print());
        return Ok(());
    }
    let cell = Fonts::new(&config.font_family.value, config.font_size.value).cell(1.0);
    let size = Size::new(COLS as f32 * cell.width, ROWS as f32 * cell.height);
    let options = SessionOptions {
        config,
        cols: COLS,
        rows: ROWS,
        ..SessionOptions::default()
    };
    iced::application(move || boot(options.clone()), update, view)
        .title("Talo · terminal")
        .window_size(size)
        .run()
}

fn boot(options: SessionOptions) -> (TerminalSession, Task<Event>) {
    let (mut session, output) = TerminalSession::spawn(options);
    if let Ok(command) = std::env::var(RUN_ENV) {
        session.input(format!("{command}\r").as_bytes());
    }
    (session, output)
}

fn update(session: &mut TerminalSession, event: Event) -> Task<Event> {
    let task = session.update(event);
    // The shell exited: close like Ghostty does.
    if session.is_closed() {
        return iced::exit();
    }
    task
}

fn view(session: &TerminalSession) -> Element<'_, Event> {
    terminal_view(session)
}
