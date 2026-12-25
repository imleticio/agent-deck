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
| `square.svg` | Lucide | stop (drawn filled) |
| `branch.svg` | Talo's `src/components/ui/branch-icon.tsx` | a branch |
| `opencode-mark.svg` | Talo's `src/features/chat/opencode-mark.tsx` (OpenCode's logo) | a chat with an OpenCode session |
| `claude-mark.svg` | Simple Icons 15.22.0, `claude.svg` (Claude's logo) | Claude's models |

The Lucide files are `lucide-static` 1.48.0 (the version of Talo's `lucide-react`), downloaded
once from `https://unpkg.com/lucide-static@1.48.0/icons/<name>.svg`; Lucide is ISC licensed, see
`LICENSE` (from the same package). The app changes Lucide's `stroke-width="2"` to Talo's 1.8 for
the sidebar icons and fills the stop square, in memory; the files are kept as published.

The Simple Icons file is CC0 1.0, from
`https://cdn.jsdelivr.net/npm/simple-icons@15.22.0/icons/claude.svg`. The logo itself is a trademark of
Anthropic: it only says whose the models are.
