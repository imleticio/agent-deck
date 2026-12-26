# talo-app

The native Talo app ([#13](https://github.com/imleticio/agent-deck/issues/13)): a window on
[iced](https://iced.rs) 0.14 that joins [`talo-core`](../talo-core) (projects, conversations,
messages and the agents: Claude Code, or OpenCode) and [`talo-terminal`](../talo-terminal) (a libghostty-vt terminal).
Sidebar, chat and a terminal per conversation, in a flat window
([#26](https://github.com/imleticio/agent-deck/issues/26)), with Lucide icons embedded as SVG:
[`assets/icons/`](assets/icons/README.md).

## Run

```sh
cargo run -p talo-app                                    # your data
AGENT_DECK_DATA_DIR=/tmp/demo cargo run -p talo-app      # separate data, to try it without touching yours
```

The app is called Talo. The binary, the bundle identifier and the data folder keep the name
`agent-deck`.

### Install it as a Mac app

([#37](https://github.com/imleticio/agent-deck/issues/37))

```sh
scripts/bundle-macos.sh                                  # makes target/release/Talo.app
cp -R target/release/Talo.app /Applications/
open /Applications/Talo.app
```

To update it, quit it and delete `/Applications/Talo.app` before the copy: `cp -R` mixes the new
one with the old one. The script needs only Rust and what macOS has, and prints the bundle's path in
its last line. If anything fails it ends with a code other than 0 and leaves the previous bundle, or
none. The app does not need the repository afterwards. It uses the same [data folder](#data-folder)
as `cargo run`, so one of them runs at a time.

It is signed for this Mac only (ad hoc): on another one macOS may block it. The version is the one in
`Cargo.toml`. In `macos/` are the `Info.plist` and `icon.icns`, the original Talo's icon.

### Data folder

Your data is in `~/Library/Application Support/agent-deck` on macOS
([#29](https://github.com/imleticio/agent-deck/issues/29)).

- **First start.** If that folder has no `talo.db` and the original Talo
  (`~/Library/Application Support/app.talo.desktop`) has one, its projects, threads, messages,
  sessions, `preferences.json` and `backgrounds/` are copied, with Talo open or closed. Talo's files
  are only read. After that the two apps share nothing: a new thread in one is not in the other. The
  copied window options that need a restart apply on the next start if the copy had to be retried.
- **If the copy fails**, the window shows `Could not copy Talo's data: <error>. Talo's data was not
  changed.` with `Retry` and `Start empty`, which goes on without Talo's threads and does not offer
  the copy again. A copy that was cut starts again from scratch on the next start.
- **Copied threads and their agents.** A Claude thread without a repo runs in the data folder's
  `scratch/`, which is now another one; if Claude does not find its session there, the thread says that
  a new one starts, without the earlier messages. An OpenCode session is linked from both apps: do
  not go on with the same thread in both.
- **One process per folder.** A second one brings the first one's window to the front, prints
  `Talo is already running.` and ends with code 0. With another `AGENT_DECK_DATA_DIR` both run.

### Variables

| Variable | Does |
| --- | --- |
| `AGENT_DECK_DATA_DIR` | uses that data folder; Talo's data is never copied to it |
| `AGENT_DECK_THEME` | `light` or `dark` (the default, whatever macOS's appearance) |
| `AGENT_DECK_AGENT` | `opencode`: new threads use OpenCode instead of Claude Code |
| `AGENT_DECK_OPENCODE_ENDPOINT` | another OpenCode server |

The `TALO_*` ones are not read any more. With only `TALO_DATA_DIR` set the app does not open: it
prints `TALO_DATA_DIR is no longer used. Use AGENT_DECK_DATA_DIR.` and ends with code 2.

Another value of `AGENT_DECK_THEME` prints `Unknown theme: <value>. Use light or dark` on stderr
and uses dark. The colors, the state colors
(`approval`, `question`, `working`, `done`, `failed`) and the radii are in `src/theme.rs`
([#26](https://github.com/imleticio/agent-deck/issues/26)): flat black, with an accent without a hue (white on
black, almost black on white) that suits any background picture.

## What it does

- **Sidebar** ([#26](https://github.com/imleticio/agent-deck/issues/26)): every
  conversation, with or without a project: [by project](#by-project) at first, or the projects (or `No
  projects yet`) and the threads [by section](#threads-in-the-sidebar), under a `New thread` row. At the bottom, `Settings`, and
  over it the agent only while it is not ready: `Claude · checking` if it takes over 3 seconds, or `Claude · error` (its dot: the
  `failed` color on an error, `approval` when any thread needs one, `question` when one waits for another answer).
  A click on a conversation opens it (highlighted); by section, a click on a project selects it for new
  threads and a second click selects no project. It is 256 px wide at first; drag its edge from 208 px to the
  window's width minus 640. A smaller window takes from it down to 208, and gives it back. `Cmd+B`,
  the button at its top or releasing the edge under 208 px hides it entirely; `Cmd+B` or the top
  bar's button brings it back with its last width. Width and visibility survive a restart.
- <a id="projects"></a>**Projects** ([#38](https://github.com/imleticio/agent-deck/issues/38)): a
  project is a folder of git. `Add project…` (also Cmd+O, and in the menus with projects) asks for a
  folder and adds its repository: a folder inside it or another of its worktrees give the main
  checkout, whose name it takes. The threads without a project that were started in one of its
  worktrees go to it, by their folder and never by a name. Another folder says
  `Not a Git repository: ~/Downloads`, and one that is there `Project already added: ~/dev/api`, and
  selects it.
  - `All projects`, over them, lists only the threads of one project (`No threads in this
    project` without any), and a new thread proposes it. It is not kept after a restart.
  - `Remove project`, over its row, takes it out of the list: its threads stay without a project and
    nothing on disk changes. With agents at work it asks first, and they go on; also with scripts, which
    are deleted with it.
  - A project whose folder is gone is gray, `Folder not found`, until it is back (it is looked for
    every 2 seconds). Its threads can be read, and new ones cannot be started in it.
  - One from before projects had a folder says `No folder`, and `Choose folder…` gives it one. It is
    never guessed.
- <a id="by-project"></a>**By project** ([#7](https://github.com/imleticio/agent-deck/issues/7)): the
  threads are under the worktree their folder is in, the innermost one, and the worktrees under their
  project, the main one first. `By project`, next to the filter, changes to the sections below and back;
  the choice survives a restart.
  - The `+` of a project (`New thread in api`) opens a new thread in its main checkout and does not fold
    it. One whose folder is gone has none; when none has it, also without projects, the `New thread` row
    is there.
  - A worktree shows its branch, or `HEAD detached @ abc1234`, and `● 3` with 3 files changed or not
    tracked; its path is in the tooltip, with `Could not read changes` when git does not say. Without
    threads it says `No threads`. `New thread here`, over it, opens a new thread in that folder as it is
    (`Current checkout`).
  - The threads of a project in none of its worktrees go after them: `Folder not found` (their worktree
    was removed; they can still be read), `Other folders` and `No repository`. The threads without a
    project are last, in `No project`.
  - Each project has a circle: the icon of its repository or, without one, the first letter or digit of
    its name on one of 8 colors, the most unlike those of the projects before it if they look alike. Two projects have the same one only when there are more than 8, and one
    more project does not change the others; without one of them, those added later may change. The icon is a `favicon`, `icon`,
    `logo`, `app-icon` or `apple-touch-icon` (`svg`, `png`, `webp`, or an `ico` with a PNG inside) in the
    root, `public`, `static`, `app`, `src/app`, `assets`, `src-tauri/icons` or `.github`. It is read out
    of the window's thread, once, and again if the folder comes back; never from outside the repository,
    nor over 2 MB or 2048 px. An `svg` is read first without drawing it: only plain shapes, gradients
    and a few clips pass, in 64 KB (`src/plain_svg.rs`), as others could end the app or never finish. One
    that cannot be read or drawn, or longer than twice its height, is as none. The lists of projects have the circle too.
  - Around it, a ring has the project's most urgent state in its color, folded or not, and the state is
    written on the right too; where the whole name does not fit with it, only its icon is, as with `Folder not found`, and the tooltip has the words. A name is only cut if it does not fit then. The blue one of a project at work turns, at 12.5 frames a second (some 3% of one core of an M4, as each draws the whole window), only while it can be seen, and is
    still with "Reduce motion" on (read at launch and when the window gets the focus). Without anything
    to say there is no ring, and a folder that is gone has a gray one, dashed.
  - A click on a heading folds it. Folded, it has how many threads there are and their most urgent
    state. Everything is unfolded when the app starts.
  - A thread is one line: the logo of its agent goes at its right end, after the state, and what it is under says
    its folder. Its time or state gives way to the actions while the pointer is on it.
  - With the pointer on a project or a worktree, `Settle all` settles its threads that ended, if there are
    two or more: not the one that is open, nor those pinned, failed, at work or waiting for you.
    `Settled 3 threads` has `Undo` for them all.
  - There is no `Working` here: a reply is in its place, with its state. The pinned threads go first in
    theirs, with a pin, and the settled ones are in a folded `Settled 2` at its end; the numbers do not
    count these.
  - What git says is looked at every 2 seconds or so, only for the unfolded projects and while the
    sidebar is there and some of the window can be seen (not minimized, hidden or wholly covered), four
    questions at a time and never two of the same worktree. Git takes no lock that an agent may need,
    downloads nothing and runs nothing that the repository says to, but the filters of its files (git-lfs).
    What is changed inside a submodule does not count.
- <a id="threads-in-the-sidebar"></a>**Threads in the sidebar**
  ([#6](https://github.com/imleticio/agent-deck/issues/6)): each row has the title and, on
  its right, one state in its color; under them, its project, or the repo's folder without one, and the branch
  (`api · fix-auth`) or `No repository`, and the logo of its agent. The state is the first that applies:

  | State | Means | Until |
  | --- | --- | --- |
  | `Approval` | its agent waits to be allowed to do something | you answer or the run ends |
  | `Question` | its agent waits for an answer | it is answered or the run ends |
  | `Failed` | its last message failed | you see it |
  | `Working 2m` | it replies, since that long ago | the run ends |
  | `Done` | its last reply ended | you see it |
  | `now`, `2m`, `3h`, `5d` | nothing new; its last activity | |

  `Approval`, `Question` and `Failed` add the first line of the request or the error, cut with `…`; the
  tooltip has the whole line. A request of a subagent marks the thread that launched it.
  `Working` lists the threads that reply and wait for nothing from you, the last one started first (a
  click on its heading folds it); `Active`, the others: who waits for
  you, then the failed ones, then the rest, the latest activity first. `Pinned` goes before them and
  `Settled` after ([below](#settle-and-pin)). A section without threads is not there. Activity is a message you sent, a
  request, or the end of a reply. A result is seen when its thread is on screen and the window has the
  focus; until then it stays, also after a restart. A reply that you or the close interrupted is
  neither `Done` nor `Failed`, and the threads from before this version count as seen. Without threads:
  `No threads yet. Press Cmd+N to start one.`
- <a id="settle-and-pin"></a>**Settle and pin** ([#36](https://github.com/imleticio/agent-deck/issues/36)):
  with the pointer on a row, `Settle` (✓, also in the top bar for the open thread) puts the thread away in `Settled` (also Cmd+Shift+S, the open
  one), folded when the app starts, one line per thread, the last one settled first. Its result counts
  as seen and its pin is lost. For 5 seconds `Settled "<title>"` has `Undo`, which leaves the thread as
  it was; settling another one takes its place. A thread that works or waits for you has no `Settle`.
  A settled thread goes back when you send a message in it, its agent asks for something, or with
  `Move to Active` in its row or in the top bar; opening it does not move it. `Pin` (also in the menu of the thread, and Cmd+Shift+P) keeps a thread in
  `Pinned` whatever its state, until `Unpin`: first who waits for you, then the last one pinned. All
  of it survives a restart; if it cannot be written, `The change could not be saved: it is lost when
  the app closes.` shows.
- <a id="thread-menu"></a>**Menu of the thread**: `⋯` in the top bar has `Rename`, `Pin` or `Unpin`, and
  `Delete`; ↑, ↓ and Enter choose, Esc or a click out of it closes it.
- **Rename** (#36): `Rename` in [that menu](#thread-menu) turns the title into a field. Enter saves it without the
  spaces around it, Esc cancels and does not stop the agent, and so does opening something else. An
  empty one says `The title cannot be empty.`; if it cannot be saved, `Could not rename the thread:
  <error>`. It neither moves the thread nor changes its time, and can be done while the agent works.
- **Delete** (#36): `Delete` in [that menu](#thread-menu) asks `Delete "<title>"?` first; Enter does nothing there. It
  deletes the thread, its messages, what its agent did, its unsent text and its terminal with what runs in it, for good,
  and opens a new thread. The files, the branches and the agent's own session stay. While the agent
  works or waits for you it is disabled: `Stop the agent before deleting this thread.`, which also
  shows if it starts with the question open. Another error is `Could not delete the thread: <error>`,
  and the thread stays.
- **Layout** (#26): flat. The chat (or Settings) fills everything right of the sidebar, after a 1 px
  line. The 52 px top bar has the thread's title, `Settle`, the menu of the thread and the buttons of the details card, the terminal and
  the side panel, shares its row with the macOS window buttons, and moves the window (a double click
  zooms it).
- <a id="over-the-field"></a>**Over the message field** of a new thread: at the left, the branch of its folder,
  which opens the menu of branches of the [details card](#details-card); at the right, the name of its
  repository's main checkout, with GitHub's mark if `origin` is there, and its path in the tooltip. Both
  are read from the folder, without the network. As the first message is sent, the row goes under the field
  on its way to the end; from then on they are in the details card.
- **Glass** (macOS, dark palette): off by default. With `Translucent window` on in Settings, the
  window opens transparent over an `NSVisualEffectView` and the sidebar is black at 85 %, so the
  blurred desktop shows through it. With "Reducir transparencia" on (read at launch), in the light
  palette or on other systems, the option has no effect and the window is opaque.
- **Messages** ([#27](https://github.com/imleticio/agent-deck/issues/27)): in order in a centered
  column of at most 736 px: mine as bubbles on the right, up to 80 % of it; the replies as markdown
  over the whole column (inline code; code blocks with their language, or `Code`; bold text and what
  touches inline code keep the font of the rest: `src/fonts.rs`);
  `Interrupted` below an interrupted reply. The reply streams in while the agent writes it. Errors
  show as a red card above the message field.
- **What the agent does** ([#30](https://github.com/imleticio/agent-deck/issues/30)): one row per
  action between the texts, where it happened: `Running cargo test`, `Reading`, `Changing` or
  `Using`, then `Ran`, `Read`, `Changed` or `Used` in the same row; with a red icon and `· failed` if
  it failed, `Declined · touch a.txt` if you declined it, `Stopped cargo test` if the turn ended before it did. Actions of the same kind without
  text between them are one row: `Read 4 files` (each file once), `Ran 3 commands · 1 failed`. Paths
  are relative to the thread's folder. A click on a row opens it, and another folds it: each command
  or path whole with its output, or `No output`, in at most 288 px, then it scrolls. `Copy` copies
  the output of one command.
  - While a thread runs, `Working for 2m 10s` is over the message field, once per second.
  - A turn that used tools folds when it ends: `Worked for 2m 10s · 1 failed` (`Stopped after`,
    `Failed after`) and its last text. A click on the line opens the rest. If you were reading
    further up, it folds when you go back to the end, so what you read does not move.
  - The agent's tasks are one row, `Tasks 2/5 · Write the test`, that opens with all of them and
    their state. Each subagent is one row, `Review the tests · Running`, then `Done` or `Failed`;
    what it writes and does is not shown, and opened it gives its report.
  - `Changed 2 files` closes the turn, with the files the agent's own tools changed, once each. What
    a command changed is not there.
- **After a restart** ([#32](https://github.com/imleticio/agent-deck/issues/32)): each turn has the
  same line, time and rows as before. They are saved as they happen in the app's own database, in
  plain text, outputs included, until you delete the thread.
  - An action that you approved says `Approved` when its row is open; also one of a subagent, which
    has its own row from then on.
  - An output of more than 8,000 characters keeps its first 2,000 and its last 6,000, with
    `Output shortened: 45120 characters hidden` between them. Once the outputs of a turn take more
    than 1 MB, its next actions say `Output not saved: this turn is too large` in place of theirs.
    Both also while the turn runs.
  - If the app died during a turn, what was running says `cargo build · Interrupted` and what waited
    for you says `Expired · Run this command? · touch a.txt`, without buttons.
  - If something cannot be saved the agent goes on, its rows are there until the app closes, and
    `This turn's activity could not be saved: <reason>` shows under the reply.
  - A row that another version of the app saved, or that is damaged, is `Unknown activity`. Without
    a time that can be read the line is `Worked · 1 failed`.
- **Reading** ([#35](https://github.com/imleticio/agent-deck/issues/35)): a thread opens at its end
  and follows the new text, as it does after sending. Scroll up more than 48 px and what you read
  stays still; `Jump to latest`, or scrolling back to the end, follows again. `Copy`, under a
  message with the pointer on it, copies it as written, Markdown included (not while the reply is being written); the one of a code
  block copies only its code. A click on an `http` or `https` link opens it in the default browser
  (`Could not open the link: <error>` if it cannot); any other one opens nothing and says
  `Only http and https links can be opened.`
- **Message field** (#27): `Ask anything…`, at least 2 lines high and at most 208 px, then it
  scrolls. Its round button sends, with text; while a reply runs it is red and stops it, also with
  text written. Esc stops the reply only when the field is empty (spaces do not count), so typing
  the next message cannot stop it by accident.
- **Images** (#48): Cmd+V, dropping files on the window or `Attach images` add PNG, JPEG, GIF and WebP
  images to the message, up to 10. One over 5 MB, the most that the agent takes, is sent as a JPEG that
  fits; a file over 50 MB is not read. Their thumbnails are over the text, with `×`, and in the thread
  they are whole, over the bubble. A click on one makes it large, from its place; a click or Esc puts it
  back. They need some text to be sent, and belong to their thread, as the unsent text does. Those sent
  are kept in `attachments/` of the data folder until their thread is deleted. The side chat takes none.
- **Model and effort** ([#33](https://github.com/imleticio/agent-deck/issues/33)): next to the
  button that sends, `Claude default` opens a panel. On its left are a search and the models that your Claude Code
  gives, each with Claude's logo and its shortcut; the ones that it calls older are under `Show more`, and a
  search finds them too. On its right, `Reasoning` is a bar that fills up from `Faster` to `Smarter`: click
  or drag it, or press ← and →. It has the levels of the model in use; `Use default` leaves the level to
  the model. They are the thread's own, also after a restart, and count from its next message; a new thread
  starts with the last ones chosen. With `Claude default` no `--model` nor `--effort` is passed. If the
  models cannot be loaded, the panel says so, with `Retry`.
- **A reply as it is written**: its new words go from blurred to sharp, one after the other. If the agent writes
  faster, so do they, up to some 80 words a second: a long text told in one go does not appear at once. The reply grows
  line by line with its words, and the scroll with it. A list, a table or a block of code comes down with its text. What a thread already had when it is opened does not move, nor does anything with less motion.
- **Who wrote each reply**: over it, the logo of its agent and the model that wrote it (`Opus 5.5`), also
  after another model is chosen or a restart. It says `Claude` until Claude Code tells the model, and in
  the replies from before this version.
- **Permission level** ([#34](https://github.com/imleticio/agent-deck/issues/34)): at the bottom left of
  the message field, how much the agent may do without asking:

  | Level | Does |
  | --- | --- |
  | `Ask first` | asks before commands and file changes |
  | `Accept edits` | edits files in the thread's folder; asks before commands |
  | `Full access` | runs commands and edits any file without asking; its name is amber |

  It is the thread's own, also after a restart. A change counts from the next message: the reply in
  progress ends with the level it started with, and its cards still wait. New threads start with
  `Default permission level` of Settings, `Accept edits` at first; a level that cannot be read is
  `Ask first`. Questions wait for you at any level, and the rules of your Claude Code settings still
  apply: `deny` blocks, `ask` asks, and what you `allow`, or Claude Code takes as read-only, runs
  without asking even with `Ask first`.
- **Claude Code** ([#25](https://github.com/imleticio/agent-deck/issues/25)): messages go to your
  `claude` command, in the chat's repo folder (or `<data_dir>/scratch` without one), and go on with
  the chat's session, also after a restart. After a reply the process waits 10 minutes for the next
  message, so that one starts sooner; 4 wait at most, and each takes about 200 MB. If none waits,
  the first letter you type starts it, except in a new thread. While it waits, what you add to the
  same session from a terminal may not be seen here. It uses the CLI's own sign-in; the app neither reads nor
  stores credentials. It is checked once at startup: if it is not installed or not signed in,
  `Claude is not available: <reason>` shows and sending is disabled; the rest works.
- **Approvals** (#25): before Claude runs a command, a card over the message field shows it whole,
  with `Decline` and `Approve`. With `Accept edits`, ordinary edits inside the project folder do not ask; edits outside
  it, through a symlink that leaves it, that Claude marks as sensitive, or to what can make something
  run later (`.git`, `.claude`, `.vscode`, `.idea`, `.husky`, `.mcp.json`, `.envrc`, `CLAUDE.md`,
  `CLAUDE.local.md`) do, and the card shows what would be written. A request that arrives
  while another chat is open waits there. Several wait in order (`1 of n`); after an answer, clicks
  are ignored for 400 ms, so a double click does not answer the next one; also when the next one takes
  the place of a request that went away. There is no time limit.
  A request of a subagent says `From subagent: <its description>`, or `From a subagent` if that is not
  known.
- **Questions** ([#31](https://github.com/imleticio/agent-deck/issues/31)): when Claude asks, a card in
  the same place shows its questions, each with its options and `Other`, which opens a field to write
  in. One option can be marked, or several if the question takes them. `Send answer` works once every
  question has an answer (a blank `Other` is none); `Skip` tells Claude that you skipped it. The turn
  goes on, with a row per question: `Answered · Which database should I use? · PostgreSQL` or
  `Skipped · Which database should I use?`. What is marked is kept while you look at another thread.
- **Requests that end without you** (#31): if the agent fails with a request open, its card stays
  without buttons, with `This request expired because the agent stopped.`, until your next message; also
  if the app died with it open.
  If you stop the reply, or the agent does not wait any more, it goes away. An answer that arrives too
  late approves nothing: `The answer did not reach the agent: <reason>`.
- **OpenCode**: chats that started with it stay with it. A reply fails after 2 minutes without
  events or 10 minutes in all. Only OpenCode 1.x works; with 2.x, sending
  says it is not supported yet.
- **New thread** ([#18](https://github.com/imleticio/agent-deck/issues/18), #27): the `New thread`
  row, the `+` of a project or Cmd+N open an empty thread, as does starting the app: `What do you want to work on?` and
  `Choose repository` over the message field, or with a repo `What do you want to work on in api?`,
  whose name opens the projects (without any, the folder picker). Its branch and its repository are
  [over the message field](#over-the-field), with `×`, which removes it. With projects, the name is the project's, `Choose project` is next to
  `Choose repository`, and the thread starts in the folder of the one chosen.
  An untouched one proposes the project of the filter or the selected one, else the repo of the most
  recently updated thread that has one
  ([#22](https://github.com/imleticio/agent-deck/issues/22)). A folder that is not a git repo shows
  talo-core's error and leaves the thread without a repo, its text intact. Nothing is saved until
  the first send, which creates the thread in the project of its repo (or none), titled with the
  message's first line (trimmed, at most 72 characters), and sends the message in it. There is one
  empty thread: opening another keeps its text and repo, and `New thread` goes back to it. If it
  cannot be created, `Could not create the thread: <error>` shows and the text goes back to the
  field.
- **Each thread keeps its own** ([#22](https://github.com/imleticio/agent-deck/issues/22)): the
  unsent text belongs to its conversation or to the draft, while the app runs, and a failed send
  gives the text back there. If the conversation's repo folder no
  longer exists nothing is sent and the chat shows `Could not send the message: the project
  folder is not available: <path>`. A message cannot be sent while the conversation's messages
  load.
- **Several replies at once** ([#28](https://github.com/imleticio/agent-deck/issues/28)): each thread
  has its own run, open or not. Coming back to one that replies shows all its text and its tool
  lines so far, and it goes on arriving; each piece shows once, also when the saved history and the
  live events overlap (`src/live.rs`). If it failed meanwhile, `Could not send the message:
  <reason>` waits there until you send another message in that thread. A Claude thread that says
  nothing, or waits for an approval, never counts as failed.
- **Settings** ([#20](https://github.com/imleticio/agent-deck/issues/20)): `Settings` shows
  the `Appearance` page, with `Agents` (#34) under it, in place of the chat, highlighted in the sidebar while open; `Settings`
  again, `New thread` or a conversation go back. `Haze background` (off by default,
  also when an image was saved before the option existed) shows the saved image at once when turned
  on. `Choose image`
  opens the file picker (png, jpg, jpeg, webp, gif); the image is decoded (to reject one that
  cannot be read: `Could not load the background image: <error>`, the preference unchanged) and
  copied with talo-core's `save_chat_background` to `<data_dir>/backgrounds/`, and the haze is
  turned on. `Remove image` forgets it. With an image and the haze on: `Show in thread` (`Before and during threads` = `all`, the default, or `Only
  before messages` = `empty`), `Empty thread intensity` and `Thread intensity` (opacities 0–70,
  24 and 14 by default, shown as a percentage of 70) and a preview (`Show thread` / `Show
  empty thread`) drawn with the same haze as the chat. `Translucent window` (off by default)
  says `Applies after restarting Talo`. Every change is written to `<data_dir>/preferences.json` (a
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
  `min(0.42, empty × 1.25)`; over the glass it stays translucent) and the message field is translucent
  (`background` 18 % in dark, a `foreground` 16 % border, the placeholder in `foreground` 94 %).
- **Menu bar** ([#37](https://github.com/imleticio/agent-deck/issues/37), macOS): `Talo`
  (`About Talo` with the version, `Settings…`, `Hide Talo`, `Hide Others`, `Show All`,
  `Quit Talo`), `File` (`New Thread`, `Add Project…`, `Close Window`), `View` (`Toggle Sidebar`,
  `Toggle Terminal`) and `Window` (`Minimize`, `Zoom`). Each item does what its button or shortcut
  does: `Settings…` also closes Settings, and with a question open they do nothing behind it. macOS
  gives their keys to the menu and not to the window, so each press acts once. While a file dialog is
  in front only `About Talo`, `Quit Talo` and macOS's own items work.
- **Where commands are found** (#37): opened from its bundle, the app asks your login shell for its
  `PATH` once per start, as a new terminal would, and looks there for `claude`, `opencode`, `gh` and
  `git`; what the agent runs gets it too. The window does not wait for it, the agent's check and any
  other command do. If the shell fails or takes more than 5 seconds it is ended, with what it
  started, and the `PATH` is the one macOS gave plus `/opt/homebrew/bin`, `/usr/local/bin` and
  `~/.local/bin`. Only `PATH` is taken. `cargo run` uses the `PATH` of its terminal, and the app's
  terminals start your shell, which makes its own.
- **Window** (#37): opens at 1100 × 700 and cannot be smaller than 848 × 560, the narrowest sidebar
  plus the least the chat needs.
- **Closing** (#28): the window's close button and Cmd+Q (also `Quit` in the menu or the Dock) ask
  first if agents are running or wait for an approval: `2 agents are still working`,
  `Closing Talo stops them. Replies so far are kept.`, `Cancel` (or Esc) and `Stop and Close`,
  which stops them all, at most 10 seconds before it ends them by force, and leaves each reply
  `Interrupted` with its text; a message its agent had not taken yet is kept too. If the last agent
  ends while it asks, the app closes, unless it failed and gave its message back. A pending
  preference (a slider not released, or a write running) is written before the exit.
- <a id="details-card"></a>**Details card.** The first button at the right of the bar shows a card over the thread with where it works:
  this computer, its checkout, the editor to open the folder in, the scripts of its project, its branch and
  what changed. It is remembered, and hides while the thread has less than 720 px, unless it is asked for
  there. The messages and the field go aside for it, and are narrower only if they have no room. Another checkout starts a new thread in it; a new thread just moves. The editors are the ones
  installed, with their own icons, and the last one chosen is kept in `preferences.json` (`"editor"`). A
  script has a name and a command, is kept with its project, and runs in a terminal of the side panel. The
  branch menu searches the local branches and those only in origin, and creates one if none is found. It never
  forces nor stashes: if git refuses, its reason is shown, and the branch cannot be changed while an agent
  works in that folder, also in a side chat, nor is a message sent while it changes. What changed opens the diff. The code is in `src/details/`; its tests, in
  `tests/details.rs`, use fake `open` and `scutil` programs.
- <a id="side-panel"></a>**Side panel**. The last button of the bar, or `Cmd+Option+B`, opens a panel at the right of the thread, 540
  px wide at first; its edge drags it, and it can cover the thread, as it does in a window without room for
  both. Each thread has its own tabs, which are there until the app closes. Without any, `Open a view` lists
  what can be opened: `Browser`, `Files`, `Terminal`, `Diff`, `Pull request`, `Linked items` and `Side chat`;
  the `+` after the tabs opens the same list. What cannot be opened is dimmed and says why. The shell of the
  panel is `src/side_panel/mod.rs`, and each view has a file beside it.
  - **Diff.** The Diff view of the side panel (`Cmd+D`) shows what changed in the thread's folder:
    `Uncommitted` (the index, the rest and the new files, against `HEAD`), `Branch` (its commits since it left
    the default branch of `origin`) or `All changes` (both together). The files go one under another, each
    with its letter, its path and its lines added and removed; a click on a heading folds its file, and the
    heading stays at the top while its lines are read. `N files` lists them to go to one. It is read again
    when a run ends, when the window gets the focus and with `Refresh`, and it keeps the scope, the place and
    what is folded. Binary files are not shown, a file with more than 1,500 lines waits for `Show diff`, and
    one whose diff is over 1 MB is only counted. Git is only asked: the index is not written, nothing goes to
    the network, and nothing that the repository configures is run but the filters of its files. The reading
    is in `talo-core/src/diff.rs`; the view is `src/side_panel/diff.rs`, over `src/code_view.rs`, which draws
    only the lines on screen.
  - **Files** (`side_panel/files.rs`) shows the files of the thread's folder as a tree: those that git tracks
    and the new ones that are not ignored, or all of them if the folder is not in a repository. The field at
    the top searches in their paths as you type, with words in any order or only some of their letters, the
    best first. The arrows move over the lines, Enter opens one and Esc clears the search. A file opens over
    the tree, or beside it when the panel is 760 px wide or more, with line numbers and the colors of its
    language; the long lines go on in the next row, so nothing is read sideways. From its heading you can copy
    its path or its contents, or reveal it in the Finder. Files over 1 MB, binary ones and links that go out of
    the folder are not shown, and it says why. Each file has the icon of its kind (`src/file_icons.rs`), from
    two published sets: see `assets/file-icons/README.md`.

    The text is edited in place (`files/editor.rs`, over the text of `files/code.rs`): selection, copy, cut and
    paste, undo and redo, and Cmd+S or `Save`; `Discard` goes back to what is on disk. A file with changes has
    a dot in the tree and in its tab, and keeps them while Talo is open, also when another file or thread is
    seen; closing the window with some asks first. `Save` writes a temporary file and renames it, keeping the
    permissions (`talo-core/src/files.rs`), and never over what somebody else wrote: if the file is not as it was read,
    it says `This file changed on disk` and offers `Reload` or `Overwrite`. One with changes that is no
    longer in the folder is over the tree, to open it and copy them. Files that are not UTF-8, with
    very long lines or without permission to write can only be read. The list and the open
    file are read again when the agent ends or the window comes back to the front, without losing the open
    folders, the search or the scroll. Only the lines on screen are laid out, and at most 100,000 files are
    listed.
  - **Browser.** A browser tab of the side panel shows a real web page, drawn by the WebKit of macOS, so Talo
    does not carry a browser of its own. Write an address, or some words to search for them on DuckDuckGo;
    `localhost`, IP addresses and `.local` names open with http, the others with https. A new tab lists the
    servers that are listening on this computer, and so does the arrow beside Browser in the launcher: Talo
    reads them with `lsof` and connects to none until you choose it. The bar goes back and forward, reloads or
    stops, and opens the page in your default browser; with the keyboard in a page, the shortcuts of Talo
    still work. Logins are kept between runs, apart from those of your browser. A page that cannot be loaded
    says why and can be tried again. Pages cannot use the camera or the microphone, download files, choose
    files to upload, or open other apps. The page is a native view above the window, so it is hidden while a
    menu or a dialog is open and while the panel slides. `cargo run -p talo-app --example web_view` checks the
    real WebKit, without a visible window and without the network.
  - **Pull request** and **Linked items**. The side panel shows the pull request of the thread's branch, read
    with the `gh` program and its own sign-in: its state, the checks (those that failed first, those that
    passed folded), the reviews, the description and the last comments. It is read again when it is shown and,
    while checks run and the window has the focus, every 20 seconds; what was there stays until the new answer
    comes. Images in those texts are not loaded, and links open in the browser. Without a pull request there
    is a form, filled in with the last commit and the repository's template or the subjects of the commits.
    `Create pull request` asks first and says what it will publish; only then is the branch pushed, if origin
    lacks commits of it and never by force, and the pull request opened. Talo does not merge or close pull
    requests. `Linked items` keeps issues and pull requests with the thread: paste a link, `owner/repo#12`, or
    `#12` for the thread's own repository, and each one shows its title and state. They are stored in the
    database and go with the thread when it is deleted.
  - **Side chat** (`side_panel/side_chat.rs`, S10). A second conversation in a tab of the side panel, beside
    the open thread. Its agent session is a fork of the thread's, so it knows everything said there up to its
    first message, and it changes nothing in the thread: not its messages, its session, its unseen mark nor
    its place in the sidebar. It has the thread's folder, branch, model and effort, and always asks before it
    changes a file. The row is dimmed until the thread has an agent session to start from. Its messages,
    activity, requests and message field are drawn by the same functions as the thread's; each conversation
    has its own `Reading` (scroll and copied marks). `Send to the thread` under a reply adds its text to the
    thread's message field, without sending it. There is one per thread: it goes on while other threads are
    open, counts as a working agent when the window closes, and closing its tab stops and deletes it. Those
    left by a quit are deleted at the next start. In the database it is a conversation with `side_of`, which
    no list of threads returns.
- **Terminals** (`terminals.rs`, #46): Cmd+J, or its button in the top bar, shows or hides a panel under the chat, which
  unfolds and folds, with up to 4 terminals per thread, in the thread's folder (or `$HOME`). Dragging its top edge
  changes its height, from 180 px to 75 % of the window. `Split right` (Cmd+D) opens another terminal at the right of the active
  one, `New terminal` (Cmd+N) one under it, and `Close terminal` (Cmd+W) closes it; the line between two shares out
  the space. Each has the name of its shell for a title, or the one its program sets (OSC 0 or 2), and with several the
  one with the keyboard has a border. Closing one with a program in front asks first: `Close terminal?`,
  `"npm" is still running and will be stopped.` With the last one the panel hides. A shell that exits leaves its screen, with
  `Shell exited with code 0` and `Restart`; it never starts again by itself. With 4 the buttons that open more are off and
  the shortcuts say `This thread already has 4 terminals`. Each thread keeps its terminals while the app runs, also
  when you switch to another one. More of them fit in tabs of the [side panel](#side-panel). Text is selected with the mouse and
  copied and pasted with Cmd+C and Cmd+V
  ([#45](https://github.com/imleticio/agent-deck/issues/45)); programs that ask for the mouse get it,
  and Shift selects in them ([details](../talo-terminal/README.md#mouse-and-clipboard)). Pasting
  several lines, or one with its line break, into a program without bracketed paste asks first:
  `Paste 3 lines?`, `Each line may run as a command.`, `Cancel` (or Esc) and `Paste`.
- **Agents in a terminal** (`agent_terminals.rs`, [#4](https://github.com/imleticio/agent-deck/issues/4)): the `Terminal`
  group of the model menu has `Claude Code`, `Codex`, `Gemini` and the commands of yours. With one chosen, `Start` takes
  the place of the message field and creates a thread whose center is the agent's terminal, in the thread's folder,
  without messages. Its row says `Running`, and then `Exited` (code 0) or `Failed`. Over its last screen it says
  `Exited with code 1`, with `Restart`, which runs the command again in the same thread, and for Claude Code also
  `Resume`, which goes on with its session. `Stop agent`, in the menu of the thread, asks it to end (SIGTERM) and ends it after
  5 seconds (SIGKILL). Closing the app counts these agents with the replies in progress; opened again, their
  threads say `The agent stopped when Talo closed`.

  The commands are in `~/.config/agent-deck/config.toml`. An entry changes a usual agent or adds one; without `name` its
  id is shown. No shell reads `command`, so it has no `~`, `$VAR` or quotes. An invalid entry is left out, and the menu
  says why:

  ```toml
  [agents.claude]
  command = ["claude", "--model", "opus"]

  [agents.aider]
  name = "Aider"
  command = ["aider", "--no-auto-commits"]
  ```

## Shortcuts

| Key | Where | Does |
| --- | --- | --- |
| Enter | message field | sends |
| Shift+Enter | message field | new line |
| Esc | message field or window (not a focused terminal) | stops the reply if the message field is empty |
| Cmd+N | anywhere (not a focused terminal under the chat) | new thread (like the `New thread` row) |
| Cmd+N, Cmd+D | a focused terminal under the chat | opens another one under it, or at its right |
| Cmd+W | a focused terminal under the chat | closes it; asks if a program is running |
| Cmd+O | anywhere | adds a project |
| Cmd+J | anywhere | shows or hides the terminals |
| Cmd+D | a thread or a new one (not a focused terminal under the chat) | shows the diff in the side panel, or closes the panel if the diff is what it shows |
| Cmd+Option+B | a thread or a new one | shows or hides the side panel |
| Cmd+B | anywhere | hides or shows the sidebar |
| Cmd+, | anywhere | opens or closes Settings |
| Cmd+Shift+S | an open thread (not a focused terminal) | settles it |
| Cmd+Shift+P | an open thread (not a focused terminal) | pins it, or unpins it |
| Cmd+Shift+M | anywhere (not a focused terminal) | opens or closes the models of the thread |
| ↑, ↓, Enter, Esc | an open menu | moves, chooses, closes it; that Esc does not stop the reply |
| Cmd+1 to Cmd+9 | the open models | chooses the model with that shortcut |
| ←, → | the open models, with nothing searched | lowers or raises the effort |
| Cmd+C | terminal | copies the selection (without one, nothing) |
| Cmd+V | terminal | pastes |
| Esc | `Paste 3 lines?` dialog | cancels the paste |
| Esc | `Close terminal?` dialog | cancels it |
| Enter, Esc | the title being renamed | saves it, cancels |
| Esc | `Delete "<title>"?` or `Remove project` dialog | cancels it |
| Cmd+Q | anywhere | closes the app; asks if agents are running |
| Cmd+H, Cmd+Option+H | anywhere | hides the app, or the others |
| Cmd+M | anywhere | minimizes the window |
| Esc | `2 agents are still working` dialog | cancels the close |

Cmd+N, Cmd+O, Cmd+J, Cmd+B and Cmd+, work only without Shift, Alt or Ctrl, the ones with Shift only without Alt or
Ctrl, and none on key repeat. A click on the
terminal gives it the keyboard; a click elsewhere (message field, sidebar) takes it back.

## Known limits

- The models are asked for once: if you update Claude Code, restart the app to see the new ones.
  They are only the ones that it lists: Claude Code 2.1.352 does not list Opus 5.6 nor Sonnet 5.6, 2.1.357 does. A thread
  with a chosen model of a version that does not have it says so when you send.
- Going back to `Claude default` in a thread that already answered goes on with the model it had: without
  `--model`, Claude Code 2.1.352 keeps the one of the session.
- Threads of OpenCode cannot choose their model ([#49](https://github.com/imleticio/agent-deck/issues/49)).
- With `Full access`, if your Claude Code settings have any `ask` rule, some commands made of several
  (`cd /tmp && touch a`) are asked although no rule names them: Claude Code does not say which. A rule is
  not seen inside `bash -c '…'`, as in the CLI.
- No "always allow", no plan mode, and no work in the background between messages.
- The project's own Claude settings apply, as in the CLI: what its `permissions` allow does not ask,
  and its hooks run.
- With OpenCode, the repo folder goes as an instruction in each message; its session does not run in
  that folder.
- The text of the replies cannot be selected with the mouse: `Copy` takes a whole message or block.
- Neither can the text of the diff in the side panel.
- A side chat needs Claude Code: threads of OpenCode have none.
- The pull request of a branch in a fork is not found.
- What the agent did before the version that saves it (#32) is not there: those replies have only their
  text. If it cannot be saved while the app closes, nothing says so.
- Claude itself replaces a very long output (one of 53,000 characters, for instance) with its start and
  the file where it left the rest: the app never gets it whole.
- What is deleted is overwritten in the database, but the disk itself, its backups and its snapshots
  may still have it.
- Claude only says what changes in its tasks, so one from before the app was opened is
  `Task #2` until it says its name.
- The place where you were reading is not kept when you open another thread.
- Removing a project forgets which of its threads were its own: added again, it takes only those whose
  folder is one of its worktrees.
- What is folded by project is not kept after a restart.
- Until git lists the worktrees of a project, its threads are together under it.
- Unsent text is lost when the app closes.
- While no agent works nothing is redrawn periodically: the times of the threads (`2m`) are updated when
  something happens in the app or its window gets the focus.
- After a restart a `Failed` thread does not say why: the error is not stored. If it cannot be stored
  that a result was seen, it may be back after a restart.
- A message that never reached its agent (its folder is gone, the agent is not available) leaves no reply
  to store: its `Failed` and its text are lost when the app closes.
- What OpenCode asks, permissions included, shows as `Question` in the sidebar but cannot be answered
  here ([#49](https://github.com/imleticio/agent-deck/issues/49)).
- Whether `Working` or `Settled` is folded is not kept after a restart. `Undo` lasts 5 seconds and is
  lost when the app closes.
- `Stop and Close` ends each `claude` and the commands that descend from it. A command that detached
  itself before (`nohup … &`), or that a finished reply left behind, is not found. If the app
  crashes or is killed, nothing is stopped by it.
- A shell configuration that starts another shell or `tmux` (`exec fish`) does not say its `PATH`: the
  usual folders are used.
- Logging out or restarting the Mac with agents running is cancelled by the question: answer it and
  try again.
- The agent is checked once, at startup: the banner stays until you restart the app.
- The stop button and Esc stop the reply of the open conversation only. To stop another one, open it.
- A message sent from a draft opens its new conversation when it is created, even if you opened
  another chat meanwhile.
- Each terminal more costs about 2 MB, and what the GPU keeps of its glyphs: they share the fonts, which cost 8 MB once.
  Terminals live until the app exits.
- The panel of the terminals is shown or hidden for every thread at once. Its height and its splits are lost when the app closes.
- Of an agent in a terminal the app knows whether it runs and how it ended, not whether it works or waits for you
  ([#5](https://github.com/imleticio/agent-deck/issues/5)); Codex cannot be resumed until then, as its session is not known.
  It uses its own settings: the permission level of the app does not apply to it.
- The terminal has no search, no rectangular selection and no clickable links, and programs cannot
  write the clipboard (OSC 52).

## Tests

```sh
cargo test -p talo-app
```

They drive `App::update` without a window (`tests/layout.rs` also lays the view out headless, with
`iced_test`, and `tests/reading.rs` keeps its scroll between messages, with `tests/common/window.rs`), on temporary data folders, with a fake OpenCode server
(`tests/agent.rs`) or a fake `claude` (`tests/claude.rs`, `tests/live_threads.rs`, `tests/closing.rs`, `tests/sidebar_states.rs`, `tests/requests.rs`, `tests/organize.rs`, `tests/choices.rs`, `tests/rename.rs`, `tests/delete.rs`, `tests/projects.rs`, `tests/by_project.rs`, `tests/project_tile.rs`). They do not depend on which agents are installed (`tests/hermetic.rs`). The
terminal tests run `/bin/sh` with `HOME=/var/empty`. `tests/bundle_script.rs` runs `scripts/bundle-macos.sh` with a `cargo` that does not build, and
`tests/menu_bar.rs` presses the keys of the real menu bar, without a window. The native folder and image dialogs, the window and the
drawing of the terminal are checked by hand.

## Out of scope

Talo's title-bar glow, the composer's backdrop blur, and the haze transitions (#20), and the other parts of #15's out of scope; renaming projects;
skills, file mentions and the GitHub panel;
switching branches; a daemon and sessions that survive closing
the app ([#3](https://github.com/imleticio/agent-deck/issues/3)); macOS notifications
([#9](https://github.com/imleticio/agent-deck/issues/9)).
