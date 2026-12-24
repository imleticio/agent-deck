//! The app with talo-core's fake `claude`, first on `PATH`.

use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::{Arc, OnceLock};

use iced::Task;
use iced::futures::stream::{self, BoxStream};
use iced::futures::{StreamExt, future};
use iced::widget::text_editor::{Action, Edit};
use iced_runtime::Action as RuntimeAction;
use talo_app::{App, Message};
use talo_core::Core;
use tempfile::{TempDir, tempdir};

use super::{boot, run};

const SUBAGENT: &str = r#"*delega*)
    use toolu_task Agent '{"description":"Run the tests"}'
    say '{"type":"assistant","parent_tool_use_id":"toolu_task","message":{"id":"msg_s","content":[{"type":"tool_use","id":"toolu_s","name":"Bash","input":{"command":"npm test"}}]}}'
    say '{"type":"control_request","request_id":"req_s","request":{"subtype":"can_use_tool","tool_name":"Bash","input":{"command":"npm test"},"tool_use_id":"toolu_s","agent_id":"agent-1"}}'
    read -r answer
    case "$answer" in *'"behavior":"allow"'*) failed=false ;; *) failed=true ;; esac
    say "{\"type\":\"user\",\"message\":{\"role\":\"user\",\"content\":[{\"tool_use_id\":\"toolu_s\",\"type\":\"tool_result\",\"content\":\"ok\",\"is_error\":$failed}]},\"parent_tool_use_id\":\"toolu_task\"}"
    result toolu_task false
    text "Lis" "to" ;;
"#;

/// Commands that say much: 53,120 characters; and 1 MB and a bit in 32 of them, then one more.
const LONG: &str = r#"*larga*)
    use l1 Bash '{"command":"cat log"}'
    many() { printf "%0$1d" 0 | sed "s/0/$2/g"; }
    answered l1 "$(many 2000 a)$(many 45120 -)$(many 6000 z)" false '{}'
    text "Lis" "to" ;;
*enorme*)
    crab=$(printf '%08000d' 0 | sed 's/0/🦀/g')
    n=0
    while [ $n -lt 32 ]; do
        n=$((n + 1))
        use "e$n" Bash "{\"command\":\"echo $n\"}"
        answered "e$n" "$crab" false '{}'
    done
    text "Lle" "no."
    use last Bash '{"command":"cat more"}'
    answered last "why" true '"Error"'
    text "Lis" "to" ;;
"#;

/// The folder of the fake `claude`, its log and its sessions; put on `PATH` once per binary, with
/// an empty `HOME`.
pub fn fake() -> &'static Path {
    static FAKE: OnceLock<TempDir> = OnceLock::new();
    FAKE.get_or_init(|| {
        let bin = tempdir().unwrap();
        let fake = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../talo-core/tests/fixtures/fake-claude.sh");
        let program = bin.path().join("claude");
        // Also a request made by a subagent: `agent_id`, and its messages have a parent.
        let script = std::fs::read_to_string(fake).unwrap();
        let known = "*permiso*)\n";
        assert_eq!(script.matches(known).count(), 1);
        let script = script.replace(known, &format!("{SUBAGENT}{LONG}{known}"));
        std::fs::write(&program, script).unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        // SAFETY: set once, inside the OnceLock, before any test of the binary creates a Core.
        unsafe {
            std::env::set_var("PATH", format!("{}:/usr/bin:/bin", bin.path().display()));
            std::env::set_var("HOME", "/var/empty");
        }
        bin
    })
    .path()
}

/// The app with a thread per title, none open.
pub async fn chats(titles: &[&str]) -> (TempDir, App, Vec<String>) {
    fake();
    let dir = tempdir().unwrap();
    let core = Core::initialize(dir.path().to_path_buf()).unwrap();
    let mut ids = Vec::new();
    for title in titles {
        let chat = core.create_conversation(None, (*title).into(), None).await;
        ids.push(chat.unwrap().id);
    }
    let app = boot(dir.path().to_path_buf()).await;
    (dir, app, ids)
}

pub fn outputs(task: Task<Message>) -> BoxStream<'static, Message> {
    match iced_runtime::task::into_stream(task) {
        Some(actions) => actions
            .filter_map(|action| {
                future::ready(match action {
                    RuntimeAction::Output(message) => Some(message),
                    _ => None,
                })
            })
            .boxed(),
        None => stream::empty().boxed(),
    }
}

pub async fn send(app: &mut App, message: Message) {
    let task = app.update(message);
    run(app, task).await;
}

/// Lists the threads by section, and not by project as at first (HU #7).
pub async fn by_section(app: &mut App) {
    assert!(app.by_project());
    send(
        app,
        Message::ByProject(talo_app::by_project::Event::ToggleView),
    )
    .await;
}

pub async fn open(app: &mut App, id: &str) {
    send(app, Message::Open(id.to_owned())).await;
}

pub fn type_text(app: &mut App, text: &str) {
    let text = Edit::Paste(Arc::new(text.to_owned()));
    let _ = app.update(Message::Edit(Action::Edit(text)));
}

/// Types `text` and sends it; the run is left to drive.
pub fn start(app: &mut App, text: &str) -> BoxStream<'static, Message> {
    type_text(app, text);
    outputs(app.update(Message::Send))
}

/// The run's messages up to the first whose debug text is `last`, not given to the app yet.
pub async fn pull_until(
    sending: &mut BoxStream<'static, Message>,
    last: impl Fn(&str) -> bool,
) -> Vec<Message> {
    let mut messages = Vec::new();
    loop {
        let message = sending.next().await.expect("the run has not ended");
        let found = last(&format!("{message:?}"));
        messages.push(message);
        if found {
            return messages;
        }
    }
}

pub async fn finish(app: &mut App, mut sending: BoxStream<'static, Message>) {
    while let Some(message) = sending.next().await {
        send(app, message).await;
    }
}
