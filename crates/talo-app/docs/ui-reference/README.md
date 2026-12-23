# UI reference (HU #15)

Captures of the Tauri Talo to compare the native app with, screen by screen
([#15](https://github.com/imleticio/agent-deck/issues/15), CA7).

## Files

| File | What it is |
| --- | --- |
| `talo-tauri-initial.png` | Tauri Talo at startup, dark: sidebar folded to its icon column, a `New chat` (welcome screen, native since #18) and the message field card. |
| `talo-tauri-dark-conversation.png` | Tauri Talo, dark, with the `Extraer talo-core` conversation open (code block, interrupted reply). |
| `native-initial.png` | The native app at startup with the same data, dark, glass on: sidebar unfolded, no conversation open (an empty card). Taken before #18: the app now starts on the `New chat` welcome screen. |
| `native-dark-conversation.png` | The native app with `Extraer talo-core` open, same data and window size as `talo-tauri-dark-conversation.png`. |
| `seed.sql` | The test data of all captures: one project (`agent-deck`, description `Talo nativo`), three conversations (two in the project, `Ideas sueltas` without one), one with a `toml` code block and an interrupted assistant message. |

The Tauri captures were downscaled from Retina (2x) to 1470 px wide (1x) with
`sips --resampleWidth 1470` to keep the repo light; `talo-tauri-dark-conversation.png` is still
about 1 MB because of the photo background.

The captures come from an isolated build of Talo (commit `ab2ebb1`) with another bundle
identifier (`app.talo.desktop.reference`), so they did not touch real data. That Talo stays dark
even with macOS in light mode. The rocket image behind the chat is a chat background chosen by the
user, out of scope: the native app uses the `background` color.

## Loading the test data

`seed.sql` fills the tables that talo-core creates, so start the app once on an empty folder,
close it, then load the file into its `talo.db`:

```sh
AGENT_DECK_DATA_DIR=/tmp/talo-ui-demo cargo run -p talo-app   # creates /tmp/talo-ui-demo/talo.db; close the window
sqlite3 /tmp/talo-ui-demo/talo.db < crates/talo-app/docs/ui-reference/seed.sql
AGENT_DECK_DATA_DIR=/tmp/talo-ui-demo cargo run -p talo-app   # shows the seed data
```

`seed.sql` starts by deleting every project, conversation and message of that database: never load
it into the real data (`~/Library/Application Support/agent-deck`, or Talo's `app.talo.desktop`). The conversations point
at `/Users/leonel/Developer/terminal` as their repo; on another machine the repo path is shown
as is.

The native captures were taken the same way: `cargo run -p talo-app` (debug) with
`AGENT_DECK_DATA_DIR` on a fresh folder loaded with `seed.sql`, the window resized to the Tauri capture's
1470×923 pt, captured on a Retina screen with `screencapture -R` and downscaled to 1470 px wide.
Both apps put the message column at the same place (x 505–1176).

## Differences with the native app

Compare `talo-tauri-dark-conversation.png` with `native-dark-conversation.png`, and
`talo-tauri-initial.png` with `native-initial.png`. Each difference is marked **intencional / fuera
de alcance** (on purpose, or in the issue's "Fuera de alcance" list) or **pendiente** (still to do).

| Area | Tauri Talo | Native app | Status |
| --- | --- | --- | --- |
| Sidebar | Starts folded to its icon column (`talo-tauri-initial.png`). | Starts unfolded; the top button folds it to the same icon column. | intencional (decided in T2) |
| Sidebar | `Projects` always says `No projects yet`. | One row per project (`agent-deck`); with no projects, `No projects yet`. | intencional (CA3) |
| Sidebar | Only the open chat is highlighted. | The project of the open chat (where `New chat` creates) is highlighted too. | intencional (#13, #18 CA4) |
| Sidebar | `New chat` row on top of `Recent chats`. | The same row (`MessageSquare`, `New thread`, under `Threads`); folded, the chat icon opens a new chat too. | igual (#18 CA1) |
| Sidebar | Empty-list text and a delete button per chat in `Recent chats`. | Not there. | pendiente / fuera de alcance (deleting chats, #18) |
| Sidebar | Hover tints the icon and the label. | Hover tints the label; the icon keeps its color. | pendiente |
| Sidebar | Titles cut to the row width. | Titles cut at 20 characters with `…`. | pendiente (iced 0.14 text has no ellipsis) |
| Card | With no chat open, the welcome screen (`Good afternoon`, `Make room for` / `what’s next.`). | `What do you want to work on in <repo>?` over the field, 736 px wide. | intencional (#27) |
| Card | Welcome letters animate in; tracked greeting, tight heading (`letter-spacing`). | One static question (#27). | intencional / fuera de alcance (animations, #18) / pendiente (iced 0.14 text has no letter spacing) |
| Composer | On the welcome screen, a taller field with larger text. | The same field as in a conversation (14 pt). | pendiente |
| Card | Rocket image behind the chat. | `background` color. | intencional / fuera de alcance (custom chat backgrounds) |
| Card | Over the glass, the card is 4 % white (translucent). | Opaque `background`. | intencional (decided in T5) |
| Card | The title lives in the chat tab. | A header with the title and the branch icon with `~/repo · branch` on top of the column. | intencional (tabs are out of scope; #13 CA2 shows title, repo and branch) |
| Messages | User bubble radius `2xl`. | Radius `2xl`. | igual (#27) |
| Messages | `Interrupted`. | `Interrupted`. | igual (#27) |
| Messages | Error card with `Retry` and `New chat` actions. | Error card without actions. | pendiente |
| Messages | `agent-pulse` / `chat-thinking` animations while a reply runs. | One text line per tool, task or status event. | intencional / fuera de alcance (animations) |
| Code | Inline code at 0.85em. | Inline code at the text size. | pendiente (iced 0.14 markdown has no inline-code size) |
| Code | Code block lines unhighlighted, horizontal scroll for long lines. | Highlighted (`Base16Ocean`), long lines wrap. | intencional (highlighting, technical notes) / pendiente (scroll) |
| Code | WebKit's monospace and SF text. | cosmic-text's system fonts; slightly different metrics. | intencional (accepted risk in the issue) |
| Composer | `Ask anything… @ files, $ skills`. | `Ask anything…`. | intencional (#27; mentions and skills are not in this app) |
| Composer | `Repository unavailable` toolbar with a branch picker. | The repository control above the draft's field: `Choose repository`, or `~/path · branch` with a `×`; the repo's name in the question opens the folder picker (#27). No chevron nor branch switching. | intencional / fuera de alcance (branch picker) |
| Composer | Model and reasoning pickers, `Check again`. | Not there. | intencional / fuera de alcance (pickers) |
| Icons | Lucide (`lucide-react` 1.48.0), Talo's branch and OpenCode marks. | The same SVGs (`assets/icons/`), stroke 1.8 in the sidebar. | igual |
| Glass | Private WindowServer blur (radius 24, adjustable), opacity setting. | Public `NSVisualEffectView` blur, fixed tint `rgb(13 15 20 / 0.85)`; no settings. | intencional (no private APIs) / fuera de alcance (settings screen) |
| Glass | Follows Reduce Transparency changes. | Reads Reduce Transparency at launch only. | pendiente |
| Title bar | Hidden title bar with chat tabs, `+` and the split button. | The system title bar with `Talo`. | intencional / fuera de alcance (chat tabs, split view) |
| Terminal | `Shell` handle under the card. | Cmd+J shows the terminal inside the card, under the chat. | intencional (CA3) |

### Manual checks still pending

- **Reduce Transparency**: System Settings › Accessibility › Display › Reduce transparency on, relaunch
  the app: the sidebar and the card's margins are the solid `sidebar` color, no glass.
- **Light palette**: `AGENT_DECK_THEME=light`: the light tokens, a solid window (no glass, as in Talo).
- **Terminal over glass**: Cmd+J with a conversation open: the terminal is opaque inside the card.
- **Stop button**: while a reply streams, the round button shows the filled square and stops it
  (also Esc).

## Haze background (HU #20)

The native app draws Talo's chat background haze (`.gradient-blur-background`), its sidebar glow
and the translucent composer from the same numbers as `index.css`
(`odd/tasks/hu-20-haze.md`, L6 and L8). Native captures with a haze are not in this folder yet:
they could not be taken safely in the session that built it (see that file's Log). What still
differs from the Tauri Talo:

| Area | Tauri Talo | Native app | Status |
| --- | --- | --- | --- |
| Title bar | The glow continues under Talo's own title bar (`.talo-titlebar::before`). | macOS's title bar, no glow. | intencional (no custom title bar) |
| Composer | `backdrop-filter: blur(16px) saturate(1.05)` over the haze. | Translucent `background` 18 % without the blur behind it. | pendiente (iced has no backdrop filter) |
| Welcome | `what’s next.` letters clipped to a 98 %→65 % gradient over the image. | One color per letter, the gradient's middle (81.5 %). | intencional (CA6 allows it) |
| Haze | 680 ms transitions between empty chat and conversation. | Switches at once once rendered; a debug build takes seconds to render a full-window haze. | pendiente |
| Haze | `blur()` fades to transparent at the element's edges; the bottom strip left by the offset is empty. | Card haze: edges extended, the last row repeated (under the ≤4 % part of the mask). The sidebar glow does fade at its edges. | intencional (not visible) |
