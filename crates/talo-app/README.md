# talo-app

The native Talo app ([#13](https://github.com/imleticio/agent-deck/issues/13)): a window on
[iced](https://iced.rs) 0.14 that joins [`talo-core`](../talo-core) (projects, conversations,
messages and the agents: Claude Code, or OpenCode) and [`talo-terminal`](../talo-terminal) (a libghostty-vt terminal).
Sidebar, chat and a terminal per conversation, in a flat window
([#26](https://github.com/imleticio/agent-deck/issues/26)), with Lucide icons embedded as SVG:
[`assets/icons/`](assets/icons/README.md).

## Run

```sh
cargo run -p talo-app                              # Talo's data: talo_core::default_data_dir()
TALO_DATA_DIR=/tmp/talo-demo cargo run -p talo-app # separate data, to try it without touching yours
```

Without `TALO_DATA_DIR` the app uses the same data as the Tauri Talo
(`~/Library/Application Support/app.talo.desktop` on macOS). New chats use Claude Code;
`TALO_AGENT=opencode` makes them use OpenCode, and `TALO_OPENCODE_ENDPOINT` points it at another
server, as in talo-core. `TALO_THEME=light` or `TALO_THEME=dark` picks the
palette (dark by default, whatever macOS's appearance); another value prints
`Tema desconocido: <valor>. Usá light o dark` on stderr and uses dark. The colors, the state colors
(`approval`, `question`, `working`, `done`, `failed`) and the radii are in `src/theme.rs`
([#26](https://github.com/imleticio/agent-deck/issues/26)): flat black, with a violet accent.

## What it does

- **Sidebar** ([#26](https://github.com/imleticio/agent-deck/issues/26)): `Projects` (or `No
  projects yet`) and `Recent chats`: a `New chat` row, then every conversation, with or without a
  project, last updated first, its title cut with `…`, a `Needs approval` tag while its agent waits
  for an answer, and its branch below. At the bottom, `Claude · checking|ready|error` (its dot: the
  `done` color when ready, `failed` on an error, `approval` when any chat needs one) and `Settings`.
  A click on a conversation opens it (highlighted); a click on a project selects it for new chats,
  a second click selects no project. It is 256 px wide at first; drag its edge from 208 px to the
  window's width minus 640. A smaller window takes from it down to 208, and gives it back. `Cmd+B`,
  the button at its top or releasing the edge under 208 px hides it entirely; `Cmd+B` or the top
  bar's button brings it back with its last width. Width and visibility survive a restart.
- **Layout** (#26): flat. The chat (or Settings) fills everything right of the sidebar, after a 1 px
  line. The 52 px top bar has the chat's title, repo and branch, shares its row with the macOS
  window buttons, and moves the window (a double click zooms it).
- **Glass** (macOS, dark palette): off by default. With `Translucent window` on in Settings, the
  window opens transparent over an `NSVisualEffectView` and the sidebar is black at 85 %, so the
  blurred desktop shows through it. With "Reducir transparencia" on (read at launch), in the light
  palette or on other systems, the option has no effect and the window is opaque.
- **Chat** (Talo's `chat-message`): the messages
  in order in a centered column (672 pt at most): mine as bubbles on the right, the replies as
  markdown on the left (inline code, code blocks with their language, highlighted);
  `Interrumpido` below an interrupted reply. The reply streams in while the agent writes it; tool,
  task, status and attention events show as one line each. A tool keeps its line when it ends, with
  `(failed)` if it did. Errors show as a red card above the
  message field, a card whose round button sends (up arrow) or, while the reply runs, stops it.
- **Claude Code** ([#25](https://github.com/imleticio/agent-deck/issues/25)): each message runs your
  `claude` command in the chat's repo folder (or `<data_dir>/scratch` without one) and goes on with
  the chat's session, also after a restart. It uses the CLI's own sign-in; the app neither reads nor
  stores credentials. It is checked once at startup: if it is not installed or not signed in,
  `Claude is not available: <reason>` shows and sending is disabled; the rest works.
- **Approvals** (#25): before Claude runs a command, a card over the message field shows it whole,
  with `Decline` and `Approve`. Ordinary edits inside the project folder do not ask; edits outside
  it, through a symlink that leaves it, that Claude marks as sensitive, or to what can make something
  run later (`.git`, `.claude`, `.vscode`, `.idea`, `.husky`, `.mcp.json`, `.envrc`, `CLAUDE.md`,
  `CLAUDE.local.md`) do, and the card shows what would be written. A request that arrives
  while another chat is open waits there. Several wait in order (`1 of n`); after an answer, clicks
  are ignored for 400 ms, so a double click does not answer the next one. There is no time limit.
- **OpenCode**: chats that started with it stay with it. A reply fails after 2 minutes without
  events or 10 minutes in all. Only OpenCode 1.x works; with 2.x, sending
  says it is not supported yet.
- **New chat** ([#18](https://github.com/imleticio/agent-deck/issues/18)): the `New chat` row
  or Cmd+N open a draft, as does starting the app: the welcome
  screen (`Good morning` before 12, `Good afternoon` until 17:59, `Good evening` from 18, local
  time; then `Make room for` / `what’s next.`) over the message field. Nothing is saved until the
  first send, which creates the conversation in the selected project (or none), titled with the
  message's first line (trimmed, at most 72 characters, `New chat` if empty), and sends the message
  in it. There is one draft: opening a conversation keeps its text and repo, and `New chat` goes
  back to it. Above the field, the repository control (`No repository`) opens a folder picker
  ([#22](https://github.com/imleticio/agent-deck/issues/22): an untouched draft suggests the repo
  of the most recently updated conversation that has one; `×` removes it): a git
  repo shows as `~/path · branch` and the conversation gets that repo and branch; another folder
  shows talo-core's error and leaves the draft without a repo. If the conversation cannot be
  created, `No se pudo crear la conversación: <error>` shows and the text goes back to the field.
- **Each chat keeps its own** ([#22](https://github.com/imleticio/agent-deck/issues/22)): the
  unsent text belongs to its conversation or to the draft, while the app runs, and a failed send
  gives the text back there. If the conversation's repo folder no
  longer exists nothing is sent and the chat shows `No se pudo enviar el mensaje: la carpeta del
  proyecto no está disponible: <path>`. A message cannot be sent while the conversation's messages
  load.
- **Settings** ([#20](https://github.com/imleticio/agent-deck/issues/20)): `Settings` shows
  the `Appearance` page in place of the chat, highlighted in the sidebar while open; `Settings`
  again, `New chat` or a conversation go back. `Haze background` (off by default,
  also when an image was saved before the option existed) shows the saved image at once when turned
  on. `Choose image`
  opens the file picker (png, jpg, jpeg, webp, gif); the image is decoded (to reject one that
  cannot be read: `Could not load the background image: <error>`, the preference unchanged) and
  copied with talo-core's `save_chat_background` to `<data_dir>/backgrounds/`, and the haze is
  turned on. `Remove image` forgets it. With an image and the haze on: `Show in chat` (`Before and during conversations` = `all`, the default, or `Only
  before messages` = `empty`), `Empty chat intensity` and `Conversation intensity` (opacities 0–70,
  24 and 14 by default, shown as a percentage of 70) and a preview (`Show conversation` / `Show
  empty chat`) drawn with the same haze as the chat. `Translucent window` (off by default)
  says `Applies after restarting agent-deck`. Every change is written to `<data_dir>/preferences.json` (a
  slider when it is released), off the UI thread,
  e.g. `{"imagePath":"/tmp/talo-demo/backgrounds/haze-….png","scope":"all","emptyOpacity":24,"sessionOpacity":14,"haze":true,"translucentWindow":false,"sidebarWidth":256,"sidebarVisible":true}`
  (a temporary file, then a rename), and read at startup: a missing or invalid file gives the
  defaults, a field of the wrong type its default, an opacity out of range is clamped. If the saved
  image no longer exists there is no background and Settings shows `The saved background image
  could not be found.`; if the file cannot be written, the change stays until the app closes and
  Settings shows `The change could not be saved: it is lost when the app closes.`.
- **Haze** (#20): with `Haze background` on and an image, the chat's side of the window shows Talo's
  `.gradient-blur-background`: the image `cover`ed and raised by `clamp(48px, 14vh, 180px)`, its
  soft (7 px) and strong (18 px) blurred copies under their masks, the scanlines and overlay, then
  `saturate(1.6) brightness(1.3)` at the empty-chat opacity, faded downwards. In a chat with
  messages it is `brightness(0.95)` at the conversation opacity with the transcript gradient on
  top; with `Only before messages` there is none. It is computed once per image, size, scale
  factor and variant on its own thread (after 150 ms without changes, one at a time), composited
  over `background` into one opaque image and kept (the last 4); idle, nothing is redrawn. In
  debug builds a full-window haze takes a few seconds to appear. While a new one renders (a
  resize, a slider drag) the previous one of the same variant stays, stretched.
- **Haze around** (#20): with the haze on and an image (whatever the scope and the chat), the sidebar shows Talo's
  glow of it (`blur(80px) saturate(1.6) brightness(0.85)` under three radial masks, at
  `min(0.42, empty × 1.25)`; over the glass it stays translucent), the message field is translucent
  (`background` 18 % in dark, a `foreground` 16 % border, the placeholder in `foreground` 94 %) and
  the welcome greeting and `what’s next.` take Talo's haze colors (`foreground` 80 %, and the
  middle of its 98 %→65 % gradient: iced text has no gradient fill).
- **Closing**: the window's close button writes a pending preference (a slider not released, or a
  write running) and then exits.
- **Terminal**: Cmd+J shows or hides a terminal under the chat, in the conversation's repo (or
  `$HOME`). Each conversation keeps its own shell while the app runs, also when you switch to
  another one. If the shell exits, Cmd+J twice starts a new one. Text is selected with the mouse and
  copied and pasted with Cmd+C and Cmd+V
  ([#45](https://github.com/imleticio/agent-deck/issues/45)); programs that ask for the mouse get it,
  and Shift selects in them ([details](../talo-terminal/README.md#mouse-and-clipboard)). Pasting
  several lines, or one with its line break, into a program without bracketed paste asks first:
  `Paste 3 lines?`, `Each line may run as a command.`, `Cancel` (or Esc) and `Paste`.

## Shortcuts

| Key | Where | Does |
| --- | --- | --- |
| Enter | message field | sends |
| Shift+Enter | message field | new line |
| Esc | message field or window (not a focused terminal) | stops the reply (like the stop button) |
| Cmd+N | anywhere | new chat (the draft, like the `New chat` row) |
| Cmd+J | anywhere | shows or hides the terminal |
| Cmd+B | anywhere | hides or shows the sidebar |
| Cmd+C | terminal | copies the selection (without one, nothing) |
| Cmd+V | terminal | pastes |
| Esc | `Paste 3 lines?` dialog | cancels the paste |

Cmd+N, Cmd+J and Cmd+B work only without Shift, Alt or Ctrl, and not on key repeat. A click on the
terminal gives it the keyboard; a click elsewhere (message field, sidebar) takes it back.

## Known limits

- No model, effort or permission level picker, no "always allow", no plan mode and no questions with
  options from Claude (they are turned off), and no work in the background between messages.
- The project's own Claude settings apply, as in the CLI: what its `permissions` allow does not ask,
  and its hooks run.
- With OpenCode, the repo folder goes as an instruction in each message; its session does not run in
  that folder.
- Unsent text is lost when the app closes.
- The agent is checked once, at startup: the banner stays until you restart the app.
- The stop button and Esc stop the reply of the open conversation only. To stop another one, open it.
- A message sent from a draft opens its new conversation when it is created, even if you opened
  another chat meanwhile.
- The Tauri Talo and this app open at the same time on the same data (SQLite) is not supported.
- Each live terminal costs about 44 MB (its own font system and glyph atlas, see
  `odd/tasks/hu-12-talo-terminal.md` L12). Terminals live until the app exits.
- The terminal panel is shown or hidden for every conversation at once, with a fixed height.
- The terminal has no search, no rectangular selection and no clickable links, and programs cannot
  write the clipboard (OSC 52).

## Tests

```sh
cargo test -p talo-app
```

They drive `App::update` without a window (`tests/layout.rs` also lays the view out headless, with
`iced_test`), on temporary data folders, with a fake OpenCode server
(`tests/agent.rs`) or a fake `claude` (`tests/claude.rs`); the welcome greeting's hour is injected (`App::with_clock`). They do not depend on which agents are installed (`tests/hermetic.rs`). The
terminal tests run `/bin/sh` with `HOME=/var/empty`. The native folder and image dialogs, the window and the
drawing of the terminal are checked by hand.

## Out of scope

Talo's title-bar glow, the composer's backdrop blur, image-clipped welcome letters and the haze transitions (#20), and the other parts of #15's out of scope; creating, renaming or deleting projects;
renaming or deleting conversations; model picker, skills, file mentions and the GitHub panel;
switching branches; detailed tool/task/attention views; a daemon and sessions that survive closing
the app ([#3](https://github.com/imleticio/agent-deck/issues/3)); macOS notifications
([#9](https://github.com/imleticio/agent-deck/issues/9)).
