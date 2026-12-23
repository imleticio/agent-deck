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
    // Same data dir as the old app (`<data_dir>/app.talo.desktop`).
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

An `AgentEvent::Approval` waits, with no time limit, until
`core.agents().respond(conversation_id, approval_id, allow)` answers it. New
conversations use Claude Code, or OpenCode with `TALO_AGENT=opencode`.

`core.agents().cancel(conversation_id, callback)` delivers its events the same
way. Git and GitHub operations are the async functions in `talo_core::git` and
`talo_core::github`.

## Left out on purpose

- **Terminal** (`terminal.rs`, `portable-pty`): replaced by agent-deck's
  libghostty-vt terminal.
- **Window** (`macos_glass.rs`, `app_icon.rs`, `window_appearance.rs`,
  `objc2`/`raw-window-handle`): window appearance belongs to the iced app.
- The Tauri entry points (`main.rs`, `lib.rs` `run()`) and the dialog plugin.
