# talo-app

The native Talo app ([#13](https://github.com/imleticio/agent-deck/issues/13)): a window on
[iced](https://iced.rs) 0.14 that joins [`talo-core`](../talo-core) (projects, conversations,
messages and the OpenCode agent) and [`talo-terminal`](../talo-terminal) (a libghostty-vt terminal).
Sidebar, chat and a terminal per conversation, with Talo's look being added in
[#15](https://github.com/imleticio/agent-deck/issues/15) (colors, `app-shell` layout, chat, Talo's
Lucide icons embedded as SVG: [`assets/icons/`](assets/icons/README.md)).

## Run

```sh
cargo run -p talo-app                              # Talo's data: talo_core::default_data_dir()
TALO_DATA_DIR=/tmp/talo-demo cargo run -p talo-app # separate data, to try it without touching yours
```

Without `TALO_DATA_DIR` the app uses the same data as the Tauri Talo
(`~/Library/Application Support/app.talo.desktop` on macOS). `TALO_OPENCODE_ENDPOINT` points the
agent at another OpenCode server, as in talo-core. `TALO_THEME=light` or `TALO_THEME=dark` picks Talo's
palette (dark by default, as Talo, whatever macOS's appearance); another value prints
`Tema desconocido: <valor>. Usá light o dark` on stderr and uses dark. The colors and radii are
Talo's `src/index.css` tokens, in `src/theme.rs`; the Tauri Talo captures to compare with are in
[`docs/ui-reference/`](docs/ui-reference/README.md).

## What it does

- **Sidebar** (Talo's `app-shell`): the fold button on top (unfolded by default; folded it is a
  column of icons), the sections `Chat` (active), `Repository`, `Agents` and `Projects` (no
  action yet), then `Projects` (or `No projects yet`) and `Recent chats`: a `New chat` row, then
  every conversation, with or without a project, last updated first, its title cut with `…` and
  its branch below. At the bottom, `OpenCode · checking|ready|error` and `Settings` (no action
  yet). A click on a conversation opens it (highlighted); a click on a project selects it for new
  chats, a second click selects no project. Folded, the chat icon opens a new chat.
- **Central panel**: a card with Talo's radius and border, holding the chat and the terminal.
- **Glass** (macOS, dark palette): like Talo, the window is transparent over an
  `NSVisualEffectView`, and the sidebar and the margins around the card are tinted
  `rgb(13 15 20 / 0.85)`, so the blurred desktop shows through them. With "Reducir transparencia"
  on (read at launch), in the light palette or on other systems, they are the solid `sidebar`
  color.
- **Chat** (Talo's `chat-message`): title, repo and branch (`~/dev/api · main`), and the messages
  in order in a centered column (672 pt at most): mine as bubbles on the right, the replies as
  markdown on the left (inline code, code blocks with their language, highlighted);
  `Interrumpido` below an interrupted reply. The reply streams in while OpenCode writes it; tool,
  task, status and attention events show as one line each. Errors show as a red card above the
  message field, a card whose round button sends (up arrow) or, while the reply runs, stops it.
- **OpenCode**: checked once at startup. If it is neither running nor installed, the banner
  `OpenCode no está disponible: <error>` shows and sending is disabled; the rest works.
- **New chat** ([#18](https://github.com/imleticio/agent-deck/issues/18)): the `New chat` row,
  Cmd+N or the folded sidebar's chat icon open a draft, as does starting the app: the welcome
  screen (`Good morning` before 12, `Good afternoon` until 17:59, `Good evening` from 18, local
  time; then `Make room for` / `what’s next.`) over the message field. Nothing is saved until the
  first send, which creates the conversation in the selected project (or none), titled with the
  message's first line (trimmed, at most 72 characters, `New chat` if empty), and sends the message
  in it. Above the field, the repository control (`No repository`) opens a folder picker: a git
  repo shows as `~/path · branch` and the conversation gets that repo and branch; another folder
  shows talo-core's error and leaves the draft without a repo. If the conversation cannot be
  created, `No se pudo crear la conversación: <error>` shows and the text goes back to the field.
- **Terminal**: Cmd+J shows or hides a terminal under the chat, in the conversation's repo (or
  `$HOME`). Each conversation keeps its own shell while the app runs, also when you switch to
  another one. If the shell exits, Cmd+J twice starts a new one.

## Shortcuts

| Key | Where | Does |
| --- | --- | --- |
| Enter | message field | sends |
| Shift+Enter | message field | new line |
| Esc | message field or window (not a focused terminal) | stops the reply (like the stop button) |
| Cmd+N | anywhere | new chat (a draft, like the `New chat` row) |
| Cmd+J | anywhere | shows or hides the terminal |

Cmd+N and Cmd+J work only without Shift, Alt or Ctrl, and not on key repeat. A click on the
terminal gives it the keyboard; a click elsewhere (message field, sidebar) takes it back.

## Known limits

- OpenCode is checked once, at startup: the banner stays until you restart the app.
- The stop button and Esc stop the reply of the open conversation only. To stop another one, open it.
- A message sent from a draft opens its new conversation when it is created, even if you opened
  another chat meanwhile.
- The Tauri Talo and this app open at the same time on the same data (SQLite) is not supported.
- Each live terminal costs about 44 MB (its own font system and glyph atlas, see
  `odd/tasks/hu-12-talo-terminal.md` L12). Terminals live until the app exits.
- The terminal panel is shown or hidden for every conversation at once, with a fixed height.

## Tests

```sh
cargo test -p talo-app
```

They drive `App::update` without a window, on temporary data folders, with a fake OpenCode server
(`tests/agent.rs`); the welcome greeting's hour is injected (`App::with_clock`). They do not depend on whether OpenCode is installed (`tests/hermetic.rs`). The
terminal tests run `/bin/sh` with `HOME=/var/empty`. The native folder dialog, the window and the
drawing of the terminal are checked by hand.

## Out of scope

Chat backgrounds and the other parts of #15's out of scope; creating, renaming or deleting projects;
renaming or deleting conversations; model picker, skills, file mentions and the GitHub panel;
switching branches; detailed tool/task/attention views; a daemon and sessions that survive closing
the app ([#3](https://github.com/imleticio/agent-deck/issues/3)); macOS notifications
([#9](https://github.com/imleticio/agent-deck/issues/9)).
