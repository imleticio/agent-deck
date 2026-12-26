# talo-terminal

A terminal widget for [iced](https://iced.rs) 0.14: your shell in a PTY, emulated by
[libghostty-vt](https://crates.io/crates/ghostty-vt) and drawn by a custom wgpu cell renderer on
iced's device. It is the HU #1 spike (`spike/terminal-render`) turned into a library
([#12](https://github.com/imleticio/agent-deck/issues/12)). The terminal's colors and font come from
Ghostty's config, with overrides in the `[terminal]` section of `~/.config/agent-deck/config.toml`.

## API

- `TerminalSession::spawn(SessionOptions) -> (TerminalSession, Task<Event>)` starts the shell. The
  PTY is read on its own thread, and the task wakes the session when output arrives.
- `terminal_view(&session) -> Element<Event>` draws the session. It fills the space its container
  gives it and resizes the grid and PTY to that space, not to the window.
- `session.update(event) -> Task<Event>` handles the events of this session (output, keys, mouse,
  wheel, paste, resize, focus) and ignores those of other sessions, so you can pass every event to
  every session. Run the task it returns: it also reads and writes the clipboard.
- `SessionOptions`: `shell` (default `$SHELL`), `args` (default `-l`), `cwd`, `cols`/`rows` (the grid
  until the widget is laid out) and `config`.
  - `environment` sets (`set`) and takes away (`removed`) variables of what runs.
  - `cwd: None` starts in `$HOME`. A leading `~` is expanded to `$HOME`.
  - If `cwd` is not a directory, the shell does not start and the widget shows
    `The folder does not exist: <path>`.
  - If the shell cannot start, the widget shows `Could not start the shell: <shell>: <reason>`.
- Focus: only a focused session gets keys. A new session is focused, so with several sessions,
  unfocus all but one with `set_focused(false)`. A click on a widget focuses its session and blurs the
  others. An unfocused terminal draws a hollow cursor.
- `session.is_closed()`: the shell exited and all its output was shown. `exit_code()` says with what, and
  `failed_to_start()` that it never ran.
- `session.stopper()`: a handle for another thread. `stop(grace)` sends SIGTERM to the process group and,
  if it is still there after `grace`, SIGKILL. It blocks until it ended, at most 2 seconds more.
- `session.title()`: what the program set with OSC 0 or 2, or the name of the shell.
- `session.program_in_front()`: the program that the shell waits for (`npm`), or `None` if it waits for a command.
- Cmd+D, Cmd+N and Cmd+W do not get to the program: they are for the app.
- `session.pending_paste() -> Option<&PastedText>`: a paste that waits for the user's answer. Show
  how many `lines()` it has and send `EventKind::ConfirmPaste` or `EventKind::CancelPaste` to the
  session. **An app that never answers leaves the terminal without keyboard** (only Esc works, and
  cancels).

```rust
use iced::{Element, Task};
use talo_terminal::config::{self, Paths};
use talo_terminal::{Event, SessionOptions, TerminalSession, terminal_view};

fn boot() -> (TerminalSession, Task<Event>) {
    TerminalSession::spawn(SessionOptions {
        cwd: Some("~/dev/api".into()),
        config: config::load(&Paths::from_env()),
        ..SessionOptions::default()
    })
}

fn update(session: &mut TerminalSession, event: Event) -> Task<Event> {
    session.update(event)
}

fn view(session: &TerminalSession) -> Element<'_, Event> {
    terminal_view(session)
}

fn main() -> iced::Result {
    iced::application(boot, update, view).run()
}
```

## Mouse and clipboard

- **Select**: drag, double click (word) or triple click (line); a click removes the selection, and so
  does typing. Past the top or bottom edge the view scrolls and the selection goes on. The colors are
  Ghostty's `selection-background` and `selection-foreground`; the one that is not set comes from
  swapping the text's color and its background.
- **Copy**: Cmd+C, without the blanks at the end of each line and with the lines split by the width
  joined. Without a selection it does nothing. Ctrl+C always goes to the program.
- **Paste**: Cmd+V, in one piece. Control characters other than tab and line breaks become spaces. A
  program with bracketed paste (mode 2004) gets the text between `\e[200~` and `\e[201~`; for another
  one, a text with a line break waits in `pending_paste()`.
- **Wheel**: a program that asked for the mouse gets it, one event per notch (or per row, with a
  trackpad); another one on the alternate screen (`less`) gets three arrows per notch; otherwise it
  moves the scrollback.
- **Mouse in programs**: one that asked for it (`htop`, `vim` with `:set mouse=a`) gets clicks and
  drags of the left, middle and right buttons. With Shift, a drag selects and the program gets
  nothing.
- Once the shell exits, the text can still be selected and copied, whatever modes the program left on.

## Examples

```sh
cargo run -p talo-terminal --example standalone                    # one terminal, like the spike
cargo run -p talo-terminal --example standalone -- --print-config  # effective config and its files
cargo run -p talo-terminal --example two-panes                     # two terminals side by side
```

`TALO_TERMINAL_RUN='<command>'` makes `standalone` type `<command>` into the shell at startup, for
measurements.

## Tests

`cargo test -p talo-terminal` runs headless: the shell, the PTY, the emulator and the grid, without a
window. They never touch the clipboard: the text goes in and out as events and tasks. The
`--print-config` tests build the `standalone` example themselves. What the terminal looks
like is checked by hand, see `spike/terminal-render/NOTAS.md`.

## Out of scope

- Shaders ([#2](https://github.com/imleticio/agent-deck/issues/2)). The grid is drawn to an offscreen
  texture and presented by a final pass (`BLIT_SHADER` in `src/render.rs`); that pass is where #2
  plugs in.
- Daemon and persistent sessions ([#3](https://github.com/imleticio/agent-deck/issues/3)).
- The optimizations listed under "Cambiar" in `spike/terminal-render/NOTAS.md`: sync tied to the
  display refresh, quad cache, avoiding the grid clone, an embedded font, and the `xterm-ghostty`
  terminfo.
- Tabs, configurable splits, search, links, rectangular selection, copy on select, and programs
  writing the clipboard (OSC 52, ignored).
