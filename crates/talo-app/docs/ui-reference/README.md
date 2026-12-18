# UI reference (HU #15)

Captures of the Tauri Talo to compare the native app with, screen by screen
([#15](https://github.com/imleticio/agent-deck/issues/15), CA7).

## Files

| File | What it is |
| --- | --- |
| `talo-tauri-initial.png` | Tauri Talo at startup, dark: sidebar folded to its icon column, a `New chat` (welcome screen, out of scope) and the message field card. |
| `talo-tauri-dark-conversation.png` | Tauri Talo, dark, with the `Extraer talo-core` conversation open (code block, interrupted reply). |
| `seed.sql` | The test data of both captures: one project (`Talo nativo`), three conversations (two in the project, `Ideas sueltas` without one), one with a `toml` code block and an interrupted assistant message. |

Both captures were downscaled from Retina (2x) to 1470 px wide (1x) with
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
TALO_DATA_DIR=/tmp/talo-ui-demo cargo run -p talo-app   # creates /tmp/talo-ui-demo/talo.db; close the window
sqlite3 /tmp/talo-ui-demo/talo.db < crates/talo-app/docs/ui-reference/seed.sql
TALO_DATA_DIR=/tmp/talo-ui-demo cargo run -p talo-app   # shows the seed data
```

`seed.sql` starts by deleting every project, conversation and message of that database: never load
it into the real data (`~/Library/Application Support/app.talo.desktop`). The conversations point
at `/Users/leonel/Developer/terminal` as their repo; on another machine the repo path is shown
as is.

## Differences with the native app

To be filled with the native captures (task T6).
