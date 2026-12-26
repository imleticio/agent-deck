# Icons

The app's icons, embedded in the binary with `include_bytes!` (`src/icons.rs`) and drawn with
iced's `svg` widget. They are the ones the Tauri Talo draws (commit `ab2ebb1`), and those of `Copy`, `Jump to
latest`, the threads' states, the agent's work and Claude's mark.

| File | Source | Used for |
| --- | --- | --- |
| `panel-left-close.svg`, `panel-left-open.svg` | Lucide | hide / show the sidebar |
| `message-square.svg` | Lucide | `New thread`, a chat without an agent |
| `folder-closed.svg` | Lucide | a project row |
| `settings-2.svg` | Lucide | `Settings` |
| `arrow-up.svg` | Lucide | send |
| `copy.svg`, `check.svg` | Lucide | `Copy`, `Copied` |
| `arrow-down.svg` | Lucide | `Jump to latest` |
| `circle-alert.svg`, `circle-question-mark.svg`, `circle-x.svg`, `loader-circle.svg`, `circle-check.svg` | Lucide | a thread's `Approval`, `Question`, `Failed`, `Working`, `Done` |
| `chevron-down.svg`, `chevron-right.svg` | Lucide | `Working`, or what a turn did, open / folded |
| `terminal.svg`, `file-text.svg`, `pencil.svg`, `wrench.svg` | Lucide | a command, a read, a change, another tool of the agent |
| `bot.svg`, `list-checks.svg` | Lucide | a subagent, the agent's tasks |
| `pin.svg` | Lucide | a pinned thread, by project |
| `plus.svg` | Lucide | a new thread in a project |
| `image.svg` | Lucide | attach images |
| `square-menu.svg` | Lucide | the card with the details of a thread |
| `panel-bottom.svg` | Lucide | the terminal under the chat |
| `panel-right.svg` | Lucide | the side panel |
| `maximize-2.svg` | Lucide | the side panel over the chat |
| `minimize-2.svg` | Lucide | and back |
| `globe.svg` | Lucide | a browser |
| `square-terminal.svg` | Lucide | a terminal of the side panel |
| `files.svg` | Lucide | the files of the folder |
| `file-diff.svg` | Lucide | what changed in it |
| `git-pull-request-arrow.svg` | Lucide | a pull request |
| `git-merge.svg` | Lucide | a merged one |
| `circle-dot.svg` | Lucide | an issue |
| `link.svg` | Lucide | the linked items |
| `messages-square.svg` | Lucide | the side chat |
| `laptop.svg` | Lucide | this computer |
| `x.svg` | Lucide | closes a tab |
| `refresh-cw.svg` | Lucide | reads or loads again |
| `arrow-left.svg` | Lucide | back |
| `arrow-right.svg` | Lucide | forward |
| `external-link.svg` | Lucide | opens it out of the app |
| `folder-open.svg` | Lucide | an open folder |
| `file.svg` | Lucide | a file |
| `play.svg` | Lucide | runs a script |
| `search.svg` | Lucide | a search field |
| `minus.svg` | Lucide | zooms out, or nothing in it |
| `trash-2.svg` | Lucide | deletes something small |
| `square-pen.svg` | Lucide | edits something small |
| `ellipsis.svg` | Lucide | what else can be done |
| `columns-2.svg` | Lucide | a terminal at the right of another |
| `square.svg` | Lucide | stop (drawn filled) |
| `branch.svg` | Talo's `src/components/ui/branch-icon.tsx` | a branch |
| `opencode-mark.svg` | Talo's `src/features/chat/opencode-mark.tsx` (OpenCode's logo) | a chat with an OpenCode session |
| `claude-mark.svg` | Simple Icons 15.22.0, `claude.svg` (Claude's logo) | Claude's models |
| `github-mark.svg` | Simple Icons 15.22.0, `github.svg` (GitHub's logo) | a repository that is on GitHub |

The Lucide files are `lucide-static` 1.48.0 (the version of Talo's `lucide-react`), downloaded
once from `https://unpkg.com/lucide-static@1.48.0/icons/<name>.svg`; Lucide is ISC licensed, see
`LICENSE` (from the same package). The app changes Lucide's `stroke-width="2"` to Talo's 1.8 for
the sidebar icons and fills the stop square, in memory; the files are kept as published.

The Simple Icons files are CC0 1.0, from
`https://cdn.jsdelivr.net/npm/simple-icons@15.22.0/icons/<name>.svg`. The logos themselves are trademarks of
Anthropic and GitHub: they only say whose the models are and where the repository is.
