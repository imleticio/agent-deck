# talo-core

Talo's backend as a plain Rust library: agents (Claude Code and OpenCode), SQLite persistence
(projects, conversations, messages), git and GitHub. It was extracted from
Talo's original Tauri app (`src-tauri/`) so the native iced UI can call it
directly instead of going through `invoke`.

## Using `Core`

`Core` replaces the old app `setup()` and the persistence commands. It is cheap
to clone and every clone shares the same database and agent service.

```rust
use talo_core::{Core, default_data_dir};

async fn demo() -> talo_core::errors::AppResult<()> {
    // agent-deck's own folder (`<data_dir>/agent-deck`), not the original Talo's.
    let data_dir = default_data_dir().expect("no user data directory");
    let core = Core::initialize(data_dir)?;

    let conversations = core.list_conversations(None).await?;
    let Some(chat) = conversations.first() else { return Ok(()) };

    // Agent events that used to be emitted as `agent:update` arrive in the callback.
    core.agents().create_session(chat.id.clone()).await?;
    let reply = core
        .agents()
        .send_with_context(chat.id.clone(), "Hello".into(), None, None, |update| {
            println!("{} {} {:?}", update.conversation_id, update.message_id, update.event);
        })
        .await?;
    println!("{}", reply.content);
    Ok(())
}
```

An `AgentEvent::Approval` or an `AgentEvent::Question` waits, with no time limit, until
`core.agents().respond(conversation_id, request_id, answer)` answers it
([below](#requests)). New conversations use Claude Code, or OpenCode with `AGENT_DECK_AGENT=opencode`;
`AGENT_DECK_OPENCODE_ENDPOINT` points it at another OpenCode server.

Each update has a `number`, 1, 2, 3, … in its thread while the app runs, and can be written to JSON
and read back; one with text says which block of the reply it is about (`part_id`).
`core.agents().thread(conversation_id)` gives the saved messages with the turns since the service
started and `last_event`, the last number they include: apply the updates after it with
`TurnSnapshot::add` and ignore the others, whichever arrives first. What a reply says after it ended
is not delivered. A turn has its texts and what the agent did in the order they began, and the
requests that wait.

`services::activity` says what a turn shows, without drawing it: `entries(turn, folder)` gives its
texts and rows (`Ran 3 commands · 1 failed`), and `details(turn, row)` the actions of one, with their
outputs, or the tasks with their states. `outcome(turn, took)` is the line of an ended turn that
used tools (`Worked for 2m 10s · 1 failed`), `last_text(entries)` what is left when it folds, and
`changed(turn, folder)` the files it changed.

From Claude Code, `TaskCreate`, `TaskUpdate` and `TaskList` become one list
(`AgentEvent::Tasks`), kept per session while the service runs. A subagent is one tool with the
action `subagent`; of what it does only the files it changed are told. The app removes
`CLAUDE_CODE_TASK_LIST_ID` from the agent's environment: every thread would share that list.

When a turn cannot be followed (the connection with the agent is lost, or its reply cannot be
saved), the agent is told to stop, the text already saved stays and the turn ends with an
`AgentEvent::Error`.

`core.agents().cancel(conversation_id, callback)` delivers its events the same
way. `core.agents().shutdown(limit)` stops every turn before the app closes: each reply stays
`Interrupted` with its text, and what has not stopped after `limit` is
ended by force. A message sent meanwhile, or that its agent had not taken yet, is saved with an
`Interrupted` reply. Stopping Claude Code also ends the commands it left running, as far as they
descend from it; one that detached from it before (`nohup … &`) is not found.

Git and GitHub operations are the async functions in `talo_core::git` and
`talo_core::github`.

## Requests

What an agent asks waits in `TurnSnapshot::requests`, oldest first, so whoever loads the thread sees
it too. `Answer` has `Approve` and `Decline` for an `Approval` (or a `bool`), and `Choices` and `Skip`
for a `Question`. `Choices` has, for each question in order, the labels chosen and the text written;
`Question::accepts` says if they answer it. Only the first answer to a request that still waits
reaches the agent. Any other is an error, `not_found` if nobody waits for it and `validation` if it is
not an answer to what was asked (then it still waits), and approves nothing.

A request ends with an `AttentionResolved` or with its turn. When the turn fails, the ones left stay
in it as expired; when it completes or the user stops it, there are none. `subagent` says who asks when it is
not the agent itself, with what it was started for if that is known.

An answer stays in the turn: a declined tool has the state `declined`, which is not a failure (one of
a subagent gets its own `Tool`, that it did not have), and each question an `AgentEvent::Answered`. `services::activity` shows them as
`Declined · touch a.txt`, `Answered · Which database? · PostgreSQL` and `Skipped · Which database?`.

Claude Code 2.1.352 asks with its tool `AskUserQuestion`, as a permission: the answers go in
`updatedInput.answers`, by the text of each question, several joined with `, `; a skipped one is a
denial. `agent_id` in a permission is the `task_id` of the subagent's `task_started`, which has its
description.

## Unseen results

`Conversation::unseen` says how the last reply of a thread ended (`Completed` or `Failed`) until
`core.mark_seen(conversation_id)`; an interrupted reply is not a result. It is stored
(`conversations.seen_sequence`, schema version 6), so it survives a restart. The threads of a version
5 database, agent-deck's or copied from Talo, count as seen. An older version of agent-deck cannot
open the database any more (`unsupported_schema`), and leaves it as it was.

## List of threads

`services::thread_state` has the rules of the list, pure and with the time as an argument: from the
`Activity` of a thread, its `State` (`Approval`, `Question`, `Failed`, `Working`, `Done` or idle, by
priority) with its label, its section (`Pinned`, `Active`, `Working` or `Settled`) and its order
(`arrange`). `together` is for a list without sections: the pinned threads, the rest, and the settled
ones apart. States are ordered, the most urgent first.

`core.place_conversation(id, placement)` stores when a thread was pinned or settled
(`Conversation::pinned_at` and `settled_at`, schema version 7), or puts it back. A settled thread is
not pinned and has no `unseen` result; put back without `seen_until`, it has the one it had. A
message sent in it puts it back, with everything before as seen. None of this is activity
(`updated_at`), nor is `core.rename_conversation`.

`core.delete_conversation(id)` deletes a thread and its messages for good, not the agent's own
session. It fails with `busy` while the agent works or waits for an answer. A message on its way
either began before, and the thread stays, or fails without reaching the agent.

## Projects

A project is a folder of git: `Project::root_path`, the root of the repository's main checkout (schema
version 12). `core.add_project(folder)` takes any folder of the repository, or of another of its
worktrees, and names the project after that root; `core.choose_project_folder(id, folder)` gives one to
a project from before, whose `root_path` is `None`, and keeps its name. Both say `Existing` if a
project has the repository already, and fail with `not_a_repository` outside of one. In the same
transaction, the threads without a project whose stored folder is the root of one of the repository's
worktrees become its own: never by name, and never one that has a project. `core.project_of(folder)`
finds the project of a folder, and a thread created in a folder without saying a project gets that one. `core.delete_project(id)` leaves its threads without a project, and
nothing on disk changes.

`worktrees::worktrees(folder)` lists what `git worktree list` does, the main one first, with their
branch or commit and whether their folder is there. Git runs with `--no-optional-locks`, so it never
makes an agent's own command fail, and is ended after 15 seconds. It downloads nothing and does not run
the `core.fsmonitor` of the repository. For a submodule the main one is its own checkout, which git does
not list. Two folders are compared without
links (`worktrees::resolved`), and `worktrees::innermost` says which worktree a folder is in.

To look again and again there are `worktrees::look`, the same list, and `worktrees::changes`, how many
files changed or are not tracked: at most four run at the same time, the others wait for their turn.
What changed inside a submodule does not count, as that would start git in it with its own settings; the
clean filters of the files (git-lfs, git-crypt) do run, since without them the count would be wrong.

## Side panel

Schema version 13 adds what the panel keeps. A version from before cannot open the database any more
(`unsupported_schema`), and leaves it as it was.

- `core.project_scripts(id)`, `add_project_script`, `change_project_script` and `delete_project_script`:
  the commands of a project, each with a name. The app runs them; this library does not.
- `core.links(id)`, `add_link` and `remove_link`: the issues and pull requests of a thread, which go with
  it when it is deleted.
- `core.create_side_conversation(id)` starts a side chat of a thread: a conversation with `side_of`, whose
  agent session is a fork of the thread's. No list of threads has it. `core.end_side_conversation(id)` stops
  it and deletes it; those left by a quit are deleted by `Core::initialize`.

What is read from the folder and stored nowhere: `diff::read` and `diff::totals`, `files::list` and
`files::read`, `worktrees::branches`, `editors`, `local_servers::local_servers` (with `lsof`) and
`computer::name` (with `scutil`). `github::branch_pull_request`, `create_pull_request` and `linked_item` use the
`gh` program with its own sign-in; `github::repository_name` only reads the address of `origin`.
Only `create_pull_request` changes something outside: it pushes the branch, never by force, and opens the
pull request.

## Models

`core.agents().models_of(agent)` gives the models of an agent that `picks_models`, today Claude Code:
the ones in its answer to `initialize`, asked for once with a `claude` that gets no message, runs none
of the user's hooks and MCP servers, and leaves no session. If it does not give them the error is
`models_unknown`, and the next call asks again.

`core.choose_model(id, choice)` stores the model and the effort of a thread (`Conversation::model`,
schema version 9; `last_model_id` is the one that answered), and `core.create` starts one with it.
Each reply keeps the model that wrote it (`Message::model_id`, schema version 11; `None` in older ones).
While it runs, `AgentEvent::Model` tells it as soon as the agent does.
Each message is sent with the choice that it gets; one that the list does not have is not sent
(`Selected Claude model is no longer available`).

## Agents in a terminal

`terminal_agents` is for command line agents that run in a terminal as a thread; they are not an
`AgentAdapter`. `Catalog::load(config_file())` gives the usual ones (`claude`, `codex`, `gemini`) with the
`[agents.<id>]` of `config.toml` over them, and `warnings` for the entries it left out.

`core.start_terminal` checks the folder and the program before it creates the thread, so that one that
cannot start leaves none, and returns the `Launch`: program, arguments, folder and `PATH`. The UI runs it,
without the variables in `INHERITED_ENV`. Claude Code gets a `--session-id`, unless its command already
chooses a session, and it is stored as the one to resume. `core.restart_terminal` runs the thread's
agent again, or resumes its session, and `core.end_terminal` stores how it ended.

`Conversation::terminal` has the agent, its session and its end (schema version 14, columns
`terminal_agent` and `terminal_end`). No end stored means that it runs, or that it stopped with the app.

## Permission levels

What an agent may do without asking, a `PermissionLevel` of each thread (`Conversation::permission`,
schema version 10; none stored is `AcceptEdits`, one that cannot be read is `AskFirst`):

| Level | Without asking |
| --- | --- |
| `AskFirst` | nothing that the agent asks for |
| `AcceptEdits` | ordinary edits in the thread's folder |
| `FullAccess` | any command, and edits anywhere |

`permission_levels(agent)` gives the ones an agent can enforce: all with Claude Code, none with
OpenCode. A run keeps the level of its message (`PromptContext::permission`, or the stored one) to its
end. A question always waits for the user.

`claude` always runs with `--permission-mode default`, and `agents/claude/permissions.rs` answers its
`can_use_tool` requests by the level. So the user's settings come first: what they `deny` never gets
here, what they `allow` and what Claude Code takes as read-only is not asked even with `AskFirst`, and
what matches an `ask` rule, or a hook of theirs asks about, is asked at every level. For a command made of several, Claude Code 2.1.352
does not say that an `ask` rule matches one of them: it only leaves `permission_suggestions` out, as it
also does for a few others. So `FullAccess` asks `get_settings` whether there are `ask` rules, and only
with some (or without an answer) such a command is shown.

## Data folder

`Core::initialize` marks every streaming reply as interrupted, so only one process at a time may
open a folder. `data_dir::FolderLock::acquire(folder)` takes its lock (`app.lock`, released by the
system when the process ends) or returns `None` when another process has it. Take it before opening
the data.

`data_dir::copy_from_talo(talo, &lock)` copies the original Talo's `talo.db` (with what is only in
its `-wal`), `preferences.json` and `backgrounds/` into the locked folder, unless that has a
`talo.db` or Talo has none. It opens Talo's database read-only and never writes Talo's files; SQLite
may leave an empty `-wal` and a `-shm` next to them. `talo.db` is moved into place last, so a copy
that fails or is cut leaves none and starts again from scratch.

## Left out on purpose

- **Terminal** (`terminal.rs`, `portable-pty`): replaced by agent-deck's
  libghostty-vt terminal.
- **Window** (`macos_glass.rs`, `app_icon.rs`, `window_appearance.rs`,
  `objc2`/`raw-window-handle`): window appearance belongs to the iced app.
- The Tauri entry points (`main.rs`, `lib.rs` `run()`) and the dialog plugin.
