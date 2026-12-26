//! HU #25: chats with Claude Code, against `fixtures/fake-claude.sh`, which answers like the real
//! command. The last test talks to the real one and only runs when asked to.

use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use talo_core::agents::claude::ClaudeAdapter;
use talo_core::agents::{
    AgentAdapter, AgentEvent, AgentModelChoice, AgentTask, Answer, PermissionLevel, PromptContext,
    Question, Subagent,
};
use talo_core::database::Database;
use talo_core::errors::AppResult;
use talo_core::models::{Message, MessageStatus};
use talo_core::services::activity;
use talo_core::services::agent::{AgentNotification, AgentService};
use talo_core::services::persistence;
use tempfile::{TempDir, tempdir};
use tokio::sync::mpsc;

struct Setup {
    db: Database,
    service: Arc<AgentService>,
    /// The fake `claude`, its log and its sessions.
    bin: TempDir,
    data: TempDir,
    repo: TempDir,
}

fn program(bin: &TempDir) -> PathBuf {
    bin.path().join("claude")
}

fn setup() -> Setup {
    let (bin, data, repo) = (tempdir().unwrap(), tempdir().unwrap(), tempdir().unwrap());
    let fake = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/fake-claude.sh");
    std::fs::copy(fake, program(&bin)).unwrap();
    std::fs::set_permissions(program(&bin), std::fs::Permissions::from_mode(0o755)).unwrap();
    let db = Database::initialize(data.path()).unwrap();
    let service = service(&db, &bin, &data);
    Setup {
        db,
        service,
        bin,
        data,
        repo,
    }
}

/// A new service on the same data, as after a restart.
fn service(db: &Database, bin: &TempDir, data: &TempDir) -> Arc<AgentService> {
    let claude = ClaudeAdapter::with_program(data.path().join("scratch"), program(bin).into());
    Arc::new(AgentService::new(db.clone(), Arc::new(claude)))
}

impl Setup {
    async fn conversation(&self) -> String {
        let chat = persistence::create_conversation(&self.db, None, "Chat".into()).unwrap();
        self.service.create_session(chat.id.clone()).await.unwrap();
        chat.id
    }

    fn context(&self) -> Option<PromptContext> {
        Some(PromptContext {
            directory: Some(self.repo.path().to_str().unwrap().to_owned()),
            ..PromptContext::default()
        })
    }

    /// Sends in the repo and gives the outcome with every event.
    async fn send(&self, id: &str, text: &str) -> (AppResult<Message>, Vec<AgentEvent>) {
        let events = Mutex::new(Vec::new());
        let send = self.service.send_with_context(
            id.to_owned(),
            text.to_owned(),
            None,
            self.context(),
            |update| events.lock().unwrap().push(update.event),
        );
        let result = tokio::time::timeout(Duration::from_secs(20), send)
            .await
            .expect("the run ends");
        (result, events.into_inner().unwrap())
    }

    /// Sends in the background; its events arrive in the channel.
    fn start(
        &self,
        id: &str,
        text: &str,
    ) -> (
        tokio::task::JoinHandle<AppResult<Message>>,
        mpsc::UnboundedReceiver<AgentEvent>,
    ) {
        let (sender, events) = mpsc::unbounded_channel();
        let (service, context) = (self.service.clone(), self.context());
        let (id, text) = (id.to_owned(), text.to_owned());
        let run = tokio::spawn(async move {
            service
                .send_with_context(id, text, None, context, move |update| {
                    let _ = sender.send(update.event);
                })
                .await
        });
        (run, events)
    }

    fn read(&self, file: &str) -> String {
        std::fs::read_to_string(self.bin.path().join(file)).unwrap_or_default()
    }

    /// Waits until the turns started `count` processes, and gives them.
    async fn started(&self, count: usize) -> Vec<String> {
        self.lines("pids", count).await
    }

    /// Waits until `file` has `count` lines, and gives them.
    async fn lines(&self, file: &str, count: usize) -> Vec<String> {
        let started = async {
            while self.read(file).lines().count() < count {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        };
        tokio::time::timeout(Duration::from_secs(20), started)
            .await
            .expect("they start");
        self.read(file).lines().map(str::to_owned).collect()
    }

    /// Waits until every process the turns started is gone: the fake `claude` and its commands.
    async fn no_process_left(&self, expected: usize) {
        let pids = self.read("pids");
        assert_eq!(pids.lines().count(), expected, "{pids}");
        for pid in pids.lines() {
            for attempt in 0.. {
                // Killed and not collected yet by its parent is gone too.
                let state = std::process::Command::new("/bin/ps")
                    .args(["-o", "stat=", "-p", pid])
                    .output()
                    .unwrap();
                let state = String::from_utf8(state.stdout).unwrap();
                if state.trim().is_empty() || state.starts_with('Z') {
                    break;
                }
                assert!(attempt < 100, "{pid} is still there: {state}");
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        }
    }

    fn last_message(&self, id: &str) -> Message {
        self.db.list_messages(id).unwrap().pop().unwrap()
    }
}

async fn approval(events: &mut mpsc::UnboundedReceiver<AgentEvent>) -> (String, String, String) {
    let wait = async {
        loop {
            if let AgentEvent::Approval { id, title, detail, .. } = events.recv().await.unwrap() {
                return (id, title, detail);
            }
        }
    };
    tokio::time::timeout(Duration::from_secs(20), wait)
        .await
        .expect("Claude asks")
}

async fn delta(events: &mut mpsc::UnboundedReceiver<AgentEvent>) {
    while !matches!(events.recv().await.unwrap(), AgentEvent::Delta { .. }) {}
}

#[tokio::test]
async fn ca2_ca3_ca4_streams_in_the_repo_and_resumes_the_session_after_a_restart() {
    let mut setup = setup();
    let id = setup.conversation().await;

    let (reply, events) = setup.send(&id, "hola").await;

    let reply = reply.unwrap();
    assert_eq!(reply.content, "Hola mundo");
    assert_eq!(reply.status, MessageStatus::Completed);
    let deltas: Vec<&str> = events
        .iter()
        .filter_map(|event| match event {
            AgentEvent::Delta { text } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(deltas, ["Hola", " mundo"]);
    // Told before its text, and saved with it.
    let model = AgentEvent::Model {
        id: "claude-opus-5-5".into(),
    };
    let told = events.iter().position(|event| *event == model).unwrap();
    let text = events.iter().position(|event| matches!(event, AgentEvent::Delta { .. }));
    assert!(told < text.unwrap());
    assert_eq!(events.iter().filter(|event| **event == model).count(), 1);
    assert_eq!(reply.model_id.as_deref(), Some("claude-opus-5-5"));
    let conversation = setup.db.get_conversation(&id).unwrap();
    assert_eq!(conversation.agent_id.as_deref(), Some("claude"));
    assert_eq!(
        conversation.last_model_id.as_deref(),
        Some("claude-opus-5-5")
    );

    setup.service = service(&setup.db, &setup.bin, &setup.data);
    let (reply, events) = setup.send(&id, "otra vez").await;

    assert_eq!(reply.unwrap().content, "Hola mundo");
    assert!(
        !events
            .iter()
            .any(|event| matches!(event, AgentEvent::Status { .. }))
    );
    let session = setup.service.get_session(id).await.unwrap().external_id;
    let log = setup.read("log");
    let runs: Vec<&str> = log
        .lines()
        .filter(|line| line.starts_with("args"))
        .collect();
    assert_eq!(runs.len(), 2, "{log}");
    assert!(
        runs[0].contains(&format!("--session-id {session}")),
        "{log}"
    );
    assert!(runs[1].contains(&format!("--resume {session}")), "{log}");
    for run in runs {
        assert!(run.contains("--permission-mode default"), "{run}");
        assert!(run.contains("--permission-prompt-tool stdio"), "{run}");
    }
    let repo = setup.repo.path().canonicalize().unwrap();
    assert_eq!(
        log.matches(&format!("cwd {}\n", repo.display())).count(),
        2,
        "{log}"
    );
    assert!(log.contains("env none 1 none"), "{log}");
    // Only what the user typed is sent.
    assert!(setup.read("prompts").contains(r#""content":"hola""#));
}

#[tokio::test]
async fn ca2_without_a_repository_it_runs_in_the_scratch_folder() {
    let setup = setup();
    let id = setup.conversation().await;

    let reply = setup.service.send(id, "hola".into(), None, |_| {}).await;

    assert_eq!(reply.unwrap().content, "Hola mundo");
    let scratch = setup.data.path().join("scratch").canonicalize().unwrap();
    let log = setup.read("log");
    assert!(
        log.contains(&format!("cwd {}\n", scratch.display())),
        "{log}"
    );
}

#[tokio::test]
async fn ca4_a_session_that_is_gone_starts_again_and_says_so() {
    let mut setup = setup();
    let id = setup.conversation().await;
    setup.send(&id, "hola").await.0.unwrap();
    let session = setup.service.get_session(id.clone()).await.unwrap();
    std::fs::remove_file(
        setup
            .bin
            .path()
            .join(format!("session-{}", session.external_id)),
    )
    .unwrap();
    setup.service = service(&setup.db, &setup.bin, &setup.data);

    let (reply, events) = setup.send(&id, "hola").await;

    assert_eq!(reply.unwrap().content, "Hola mundo");
    let notices = events
        .iter()
        .filter(|event| matches!(event, AgentEvent::Status { text } if text.contains("no longer has this thread's session")))
        .count();
    assert_eq!(notices, 1);
}

#[tokio::test]
async fn ca3_ca5_a_command_waits_for_approval_and_the_answer_reaches_claude() {
    for (allow, outcome, state) in [(true, "permitido", "completed"), (false, "negado", "declined")] {
        let setup = setup();
        let id = setup.conversation().await;
        let (run, mut events) = setup.start(&id, "pide permiso");

        let (request, title, detail) = approval(&mut events).await;
        assert_eq!(title, "Run this command?");
        assert_eq!(detail, "touch a.txt && echo ok");
        assert!(!run.is_finished());
        assert_eq!(setup.read("answers"), "", "nothing is answered for me");
        setup
            .service
            .respond(id.clone(), request.clone(), allow)
            .await
            .unwrap();

        let reply = run.await.unwrap().unwrap();
        // Text before and after a tool is two paragraphs.
        assert_eq!(reply.content, format!("Voy a probar.\n\n{outcome}"));
        let mut rest = Vec::new();
        while let Some(event) = events.recv().await {
            rest.push(event);
        }
        assert!(
            rest.iter().any(
                |event| matches!(event, AgentEvent::AttentionResolved { id } if *id == request)
            )
        );
        assert!(rest.iter().any(|event| matches!(
            event,
            AgentEvent::Tool { id, state: ended, output: Some(output), .. }
                if id == "toolu_1" && ended == state && output == "salida"
        )));
        let answer = setup.read("answers");
        if allow {
            // What was approved is what runs.
            assert!(
                answer.contains(r#""command":"touch a.txt && echo ok""#),
                "{answer}"
            );
        } else {
            assert!(answer.contains(r#""behavior":"deny""#), "{answer}");
        }
        // The run is over: nothing waits for an answer.
        assert!(setup.service.respond(id, request, true).await.is_err());
    }
}

#[tokio::test]
async fn ca5_only_ordinary_edits_inside_the_project_are_not_asked() {
    let setup = setup();
    let repo = setup.repo.path().canonicalize().unwrap();
    let outside = tempdir().unwrap();
    std::fs::create_dir(repo.join("src")).unwrap();
    symlink(outside.path(), repo.join("link")).unwrap();
    symlink(outside.path().join("missing"), repo.join("dangling")).unwrap();
    symlink(repo.join("src"), repo.join("inner")).unwrap();
    let id = setup.conversation().await;

    let inside = ["src/new.rs", "new/deep/file.rs", "inner/a.rs", ".gitignore"];
    for path in inside {
        let path = repo.join(path);
        let (reply, events) = setup.send(&id, &format!("edita:{}", path.display())).await;
        assert_eq!(reply.unwrap().content, "permitido", "{}", path.display());
        assert!(
            !events
                .iter()
                .any(|event| matches!(event, AgentEvent::Approval { .. }))
        );
        assert!(events.iter().any(|event| matches!(
            event,
            AgentEvent::Tool { files, state, .. }
                if state == "completed" && files == &[path.display().to_string()]
        )));
    }

    let sibling = PathBuf::from(format!("{}-other/a.rs", repo.display()));
    let asked = [
        outside.path().join("a.rs"),
        sibling,
        repo.join("link/a.rs"),
        repo.join("dangling"),
        repo.join("src/../../a.rs"),
        repo.join(".git/hooks/pre-commit"),
        repo.join(".Claude/settings.json"),
        repo.join(".mcp.json"),
        repo.join("src/.MCP.j\u{17f}on"),
        repo.join(".envrc"),
        repo.join("CLAUDE.md"),
        repo.join("src/claude.local.md"),
        // Only absolute paths say where they end: the home folder is not one named `~` here.
        PathBuf::from("~/.zshrc"),
        PathBuf::from("src/a.rs"),
    ];
    for path in asked {
        let (run, mut events) = setup.start(&id, &format!("edita:{}", path.display()));
        let (request, title, detail) = approval(&mut events).await;
        assert_eq!(title, "Edit this file?");
        assert_eq!(detail, format!("{}\n\nx", path.display()));
        setup
            .service
            .respond(id.clone(), request, false)
            .await
            .unwrap();
        assert_eq!(run.await.unwrap().unwrap().content, "negado");
    }

    // One that Claude marks as special.
    let (run, mut events) = setup.start(&id, "sensible");
    let (request, ..) = approval(&mut events).await;
    setup.service.respond(id, request, false).await.unwrap();
    assert_eq!(run.await.unwrap().unwrap().content, "negado");
}

#[tokio::test]
async fn ca5_an_approval_shows_everything_that_would_be_done() {
    let setup = setup();
    let id = setup.conversation().await;
    for (prompt, title, shown) in [
        (
            "reemplaza",
            "Edit this file?",
            "/etc/hosts\n\nEvery occurrence:\n- uno\n- dos\n+ tres".to_owned(),
        ),
        (
            "cuaderno",
            "Edit this file?",
            "/tmp/a.ipynb\n\n{\n  \"new_source\": \"print(1)\"\n}".to_owned(),
        ),
        (
            "externa",
            "Allow mcp__web__post?",
            format!("{{\n  \"body\": \"{}FIN\"\n}}", "0".repeat(9000)),
        ),
    ] {
        let (run, mut events) = setup.start(&id, prompt);
        let (request, asked, detail) = approval(&mut events).await;
        assert_eq!(asked, title);
        assert_eq!(detail, shown);
        setup
            .service
            .respond(id.clone(), request, false)
            .await
            .unwrap();
        assert_eq!(run.await.unwrap().unwrap().content, "negado");
    }
}

#[tokio::test]
async fn ca5_a_request_this_app_does_not_know_is_refused_and_the_turn_goes_on() {
    let setup = setup();
    let id = setup.conversation().await;

    let (reply, _) = setup.send(&id, "desconocido").await;

    assert_eq!(reply.unwrap().content, "sigo");
    assert!(setup.read("answers").contains("Not supported"));
}

#[tokio::test]
async fn ca8_stop_interrupts_keeps_the_text_and_the_chat_goes_on() {
    // The second one does not listen to the interrupt and is ended by force; the third waits for
    // an approval.
    for text in ["lento", "sordo", "permiso"] {
        let setup = setup();
        let id = setup.conversation().await;
        let (run, mut events) = setup.start(&id, text);
        if text == "permiso" {
            approval(&mut events).await;
        } else {
            delta(&mut events).await;
        }

        let stop = setup.service.cancel(id.clone(), |_| {});
        tokio::time::timeout(Duration::from_secs(20), stop)
            .await
            .expect("stop ends")
            .unwrap();

        assert_eq!(run.await.unwrap().unwrap_err().kind, "cancelled");
        let reply = setup.last_message(&id);
        assert_eq!(reply.status, MessageStatus::Interrupted);
        assert!(!reply.content.is_empty(), "{text}");
        let (reply, _) = setup.send(&id, "hola").await;
        assert_eq!(reply.unwrap().content, "Hola mundo", "{text}");
        assert!(setup.read("log").contains("--resume"), "{text}");
    }
}

#[tokio::test]
async fn ca9_failures_say_why() {
    let setup = setup();
    let id = setup.conversation().await;

    let (reply, _) = setup.send(&id, "muere").await;
    let error = reply.unwrap_err().message;
    assert!(error.contains("ended early"), "{error}");
    assert!(error.contains("se rompió algo"), "{error}");
    assert_eq!(setup.last_message(&id).status, MessageStatus::Failed);

    let (reply, _) = setup.send(&id, "login").await;
    assert_eq!(reply.unwrap_err().message, "Please run /login");

    // The chat still works.
    let (reply, _) = setup.send(&id, "hola").await;
    assert_eq!(reply.unwrap().content, "Hola mundo");
}

#[tokio::test]
async fn ca9_the_status_says_what_is_missing() {
    let setup = setup();
    let info = setup.service.status().await.unwrap();
    assert_eq!((info.name, info.problem), ("Claude", None));
    assert!(info.available);

    std::fs::write(setup.bin.path().join("signed-out"), "").unwrap();
    let info = setup.service.status().await.unwrap();
    assert!(info.installed && !info.available);
    assert!(info.problem.unwrap().contains("claude auth login"));

    std::fs::remove_file(program(&setup.bin)).unwrap();
    let info = setup.service.status().await.unwrap();
    assert!(!info.installed && !info.available);
    assert!(info.problem.unwrap().contains("not installed"));
    let chat = persistence::create_conversation(&setup.db, None, "Chat".into()).unwrap();
    let error = setup.service.create_session(chat.id).await.unwrap_err();
    assert_eq!(error.kind, "not_installed");
}

#[tokio::test]
async fn a_turn_without_text_and_a_subagent_s_own_text() {
    let setup = setup();
    let id = setup.conversation().await;
    let (reply, _) = setup.send(&id, "mudo").await;
    assert_eq!(reply.unwrap().content, "_Finished without a text reply._");
    let (reply, _) = setup.send(&id, "subagente").await;
    assert_eq!(reply.unwrap().content, "Listo");
}

#[tokio::test]
async fn two_chats_at_once_do_not_mix() {
    let setup = setup();
    let (a, b) = (setup.conversation().await, setup.conversation().await);
    let (run, mut events) = setup.start(&a, "pide permiso");
    let (request, ..) = approval(&mut events).await;

    let (reply, other) = setup.send(&b, "hola").await;

    assert_eq!(reply.unwrap().content, "Hola mundo");
    assert!(
        !other
            .iter()
            .any(|event| matches!(event, AgentEvent::Approval { .. }))
    );
    // Another chat's request cannot be answered from here.
    assert!(
        setup
            .service
            .respond(b, request.clone(), true)
            .await
            .is_err()
    );
    setup.service.respond(a, request, true).await.unwrap();
    assert_eq!(
        run.await.unwrap().unwrap().content,
        "Voy a probar.\n\npermitido"
    );
}

/// HU #28 CA8: a command that ignores a polite stop goes with the turn that started it, whether
/// Claude obeys the interrupt or not.
#[tokio::test]
async fn hu28_stopping_leaves_no_process_behind() {
    for text in ["terco lento", "terco sordo", "terco permiso"] {
        let setup = setup();
        let id = setup.conversation().await;
        let (run, mut events) = setup.start(&id, text);
        if text.contains("permiso") {
            approval(&mut events).await;
        } else {
            delta(&mut events).await;
        }

        setup.service.cancel(id.clone(), |_| {}).await.unwrap();

        setup.no_process_left(2).await;
        assert_eq!(run.await.unwrap().unwrap_err().kind, "cancelled");
        assert_eq!(setup.last_message(&id).status, MessageStatus::Interrupted);
    }
}

/// HU #28 CA8: closing stops every thread, one that writes, one that waits for an approval and one
/// that listens to nothing.
#[tokio::test]
async fn hu28_ca8_closing_stops_every_thread_and_leaves_no_process() {
    let setup = setup();
    let mut runs = Vec::new();
    for text in ["terco lento", "terco permiso", "terco sordo"] {
        let id = setup.conversation().await;
        let (run, mut events) = setup.start(&id, text);
        if text.contains("permiso") {
            approval(&mut events).await;
        } else {
            delta(&mut events).await;
        }
        runs.push((id, run));
    }

    setup.service.shutdown(Duration::from_secs(10)).await;

    setup.no_process_left(6).await;
    for ((id, run), text) in runs.into_iter().zip(["Pensando", "Voy a probar.", "Pensando"]) {
        assert_eq!(run.await.unwrap().unwrap_err().kind, "cancelled");
        let reply = setup.last_message(&id);
        assert_eq!(reply.status, MessageStatus::Interrupted);
        assert_eq!(reply.content, text);
    }
}

/// HU #28 CA8: a process that does not even read what it is sent is ended by force, with its
/// command, when the time to stop is over.
#[tokio::test]
async fn hu28_ca8_a_process_that_does_not_read_is_killed_when_the_time_is_over() {
    let setup = setup();
    let id = setup.conversation().await;
    std::fs::write(setup.bin.path().join("blocked"), "").unwrap();
    // More than a pipe holds, so writing it never ends.
    let (run, _events) = setup.start(&id, &"x".repeat(1 << 20));
    setup.started(2).await;

    let closed = setup.service.shutdown(Duration::from_millis(100));
    tokio::time::timeout(Duration::from_secs(20), closed)
        .await
        .expect("closing ends");

    setup.no_process_left(2).await;
    assert_eq!(run.await.unwrap().unwrap_err().kind, "cancelled");
    assert_eq!(setup.last_message(&id).status, MessageStatus::Interrupted);
}

/// HU #28 CA8: whoever ends a process by force may be dropped before it is done. The next one ends
/// what is left: here, a command that ignores every polite signal.
#[tokio::test]
async fn hu28_ca8_an_end_by_force_cut_half_way_is_finished_by_the_next_one() {
    for claude_is_gone in [false, true] {
        let setup = setup();
        let scratch = setup.data.path().join("scratch");
        let claude = ClaudeAdapter::with_program(scratch, program(&setup.bin).into());
        let session = claude.create_session("Thread").await.unwrap();
        std::fs::write(setup.bin.path().join("blocked"), "").unwrap();
        claude.send_message(&session, "hola", None).await.unwrap();
        let pids = setup.started(2).await;

        {
            let mut kill = claude.kill(&session);
            // It begins, and is dropped at once or when `claude` itself is gone.
            let _ = futures_util::poll!(&mut kill);
            if claude_is_gone {
                tokio::select! {
                    () = gone(&pids[0]) => {}
                    _ = &mut kill => {}
                }
            }
        }
        claude.kill(&session).await.unwrap();

        setup.no_process_left(2).await;
    }
}

/// Waits until `pid` ended, collected or not.
async fn gone(pid: &str) {
    loop {
        let mut ps = tokio::process::Command::new("/bin/ps");
        let state = ps.args(["-o", "stat=", "-p", pid]).output().await.unwrap();
        let state = String::from_utf8(state.stdout).unwrap();
        if state.trim().is_empty() || state.starts_with('Z') {
            return;
        }
    }
}

/// HU #28 CA6 with a real process: the reply cannot be saved, so Claude does not go on alone.
#[tokio::test]
async fn hu28_ca6_a_reply_that_cannot_be_saved_ends_its_process() {
    let setup = setup();
    let id = setup.conversation().await;
    rusqlite::Connection::open(setup.data.path().join("talo.db"))
        .unwrap()
        .execute_batch(
            "CREATE TRIGGER refuse BEFORE UPDATE ON messages WHEN NEW.content != ''
             BEGIN SELECT RAISE(ABORT, 'disk full'); END",
        )
        .unwrap();

    let (reply, _) = setup.send(&id, "terco lento").await;

    assert!(reply.unwrap_err().message.contains("constraint failed"));
    setup.no_process_left(2).await;
    assert_eq!(setup.last_message(&id).status, MessageStatus::Failed);
}

/// The task lists told, in order, as `label state`.
fn task_lists(events: &[AgentEvent]) -> Vec<Vec<String>> {
    let line = |task: &AgentTask| format!("{} {}", task.label, task.state);
    events
        .iter()
        .filter_map(|event| match event {
            AgentEvent::Tasks { tasks } => Some(tasks.iter().map(line).collect()),
            _ => None,
        })
        .collect()
}

/// The names of the tools told.
fn tools(events: &[AgentEvent]) -> Vec<&str> {
    events
        .iter()
        .filter_map(|event| match event {
            AgentEvent::Tool { name, .. } => Some(name.as_str()),
            _ => None,
        })
        .collect()
}

#[tokio::test]
async fn hu30_ca6_the_task_tools_are_one_list_that_goes_on_in_the_next_messages() {
    let setup = setup();
    let id = setup.conversation().await;
    let (reply, events) = setup.send(&id, "tareas").await;

    assert_eq!(reply.unwrap().content, "Listo");
    let lists = task_lists(&events);
    // Three created and four updates; the one of a task that does not exist changes nothing.
    assert_eq!(lists.len(), 7);
    assert_eq!(lists[0], ["Read the code pending"]);
    assert_eq!(
        lists[5],
        [
            "Read the code completed",
            "Write the test active",
            "Tidy up pending"
        ]
    );
    assert_eq!(
        lists[6],
        ["Read the code completed", "Write the test active"]
    );
    // The list says it all: its tools are not shown too.
    assert_eq!(tools(&events), ["ToolSearch", "ToolSearch"]);

    let (_, events) = setup.send(&id, "retoma").await;
    assert_eq!(
        task_lists(&events).last().unwrap(),
        &["Read the code completed", "Write it all completed"]
    );
    let (_, events) = setup.send(&id, "lista").await;
    assert_eq!(task_lists(&events), [["Ship it pending"]]);
    // Another thread has its own.
    let other = setup.conversation().await;
    let (_, events) = setup.send(&other, "lista").await;
    assert_eq!(task_lists(&events), [["Ship it pending"]]);
}

/// After a restart Claude goes on with a list this app does not know.
#[tokio::test]
async fn hu30_ca6_a_task_from_before_a_restart_has_its_number() {
    let mut setup = setup();
    let id = setup.conversation().await;
    setup.send(&id, "tareas").await.0.unwrap();
    setup.service = service(&setup.db, &setup.bin, &setup.data);
    let (_, events) = setup.send(&id, "retoma").await;
    assert_eq!(task_lists(&events)[0], ["Task #2 completed"]);
    assert_eq!(task_lists(&events)[1], ["Write it all completed"]);
}

#[tokio::test]
async fn hu30_ca8_a_subagent_is_one_action_and_nothing_it_says_is_in_the_reply() {
    let setup = setup();
    let id = setup.conversation().await;
    let (reply, events) = setup.send(&id, "delega").await;

    assert_eq!(reply.unwrap().content, "Listo");
    let folder = setup.repo.path().canonicalize().unwrap();
    let mut told: Vec<(&str, &str, &str, Option<&str>, usize)> = Vec::new();
    for event in &events {
        if let AgentEvent::Tool {
            id,
            title,
            state,
            action,
            output,
            files,
            ..
        } = event
        {
            assert_eq!(action, "subagent");
            let output = output.as_deref();
            told.push((id, title, state, output, files.len()));
        }
    }
    let error = Some("Agent type 'nonexistent-type' not found.");
    assert_eq!(
        told,
        [
            ("a1", "Review the tests", "running", None, 0),
            // What it changed counts; what it could not change does not.
            ("a1", "Review the tests", "running", None, 1),
            // What a subagent of its own changed, too.
            ("a1", "Review the tests", "running", None, 2),
            // Its report, without what Claude Code adds around it.
            ("a1", "Review the tests", "completed", Some("done"), 2),
            ("a2", "Review B", "running", None, 0),
            ("a2", "Review B", "error", error, 0),
        ]
    );
    let changed = ["nested.rs", "deep.rs"].map(|file| folder.join(file).display().to_string());
    assert!(
        events
            .iter()
            .any(|event| matches!(event, AgentEvent::Tool { files, .. } if *files == changed))
    );
}

/// Claude Code answers an interrupted command as if it had failed.
#[tokio::test]
async fn hu30_a_command_in_progress_when_i_stop_does_not_fail() {
    let setup = setup();
    let id = setup.conversation().await;
    let (run, mut events) = setup.start(&id, "corre");
    while !matches!(events.recv().await.unwrap(), AgentEvent::Tool { .. }) {}
    setup.service.cancel(id.clone(), |_| {}).await.unwrap();
    assert_eq!(run.await.unwrap().unwrap_err().kind, "cancelled");
    let turn = setup.service.thread(id).await.unwrap().turns.pop().unwrap();
    assert_eq!(turn.status, MessageStatus::Interrupted);
    let labels: Vec<_> = talo_core::services::activity::entries(&turn, None);
    assert!(
        matches!(&labels[..], [talo_core::services::activity::Entry::Row(row)]
            if row.label == "Stopped sleep 20"),
        "{labels:?}"
    );
}

async fn questions(events: &mut mpsc::UnboundedReceiver<AgentEvent>) -> (String, Vec<Question>) {
    loop {
        if let AgentEvent::Question { id, questions, .. } = events.recv().await.unwrap() {
            return (id, questions);
        }
    }
}

impl Setup {
    /// What the last turn of `id` shows, with its state.
    async fn rows(&self, id: &str) -> Vec<String> {
        let turn = self.service.thread(id.to_owned()).await.unwrap().turns.pop().unwrap();
        activity::entries(&turn, None)
            .into_iter()
            .filter_map(|entry| match entry {
                activity::Entry::Row(row) => Some(row.line()),
                _ => None,
            })
            .collect()
    }

    /// The last answer Claude got.
    fn answered(&self) -> serde_json::Value {
        let answers = self.read("answers");
        serde_json::from_str(answers.lines().last().expect("an answer")).unwrap()
    }
}

fn choices(answers: &[&[&str]]) -> Answer {
    let texts = |texts: &&[&str]| texts.iter().map(|text| (*text).to_owned()).collect();
    Answer::Choices(answers.iter().map(texts).collect())
}

#[tokio::test]
async fn hu31_ca1_ca2_ca8_a_question_is_asked_and_its_answer_reaches_claude() {
    let setup = setup();
    let id = setup.conversation().await;
    let (run, mut events) = setup.start(&id, "pregunta");

    let (request, asked) = questions(&mut events).await;

    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0].text, "Which database should I use?");
    assert!(!asked[0].multiple);
    let options: Vec<_> = asked[0]
        .options
        .iter()
        .map(|option| (option.label.as_str(), option.description.as_str()))
        .collect();
    assert_eq!(options, [("SQLite", "One file."), ("PostgreSQL", "A server.")]);
    assert!(setup.rows(&id).await.is_empty(), "the tool itself has no row");
    let answer = choices(&[&["PostgreSQL"]]);
    setup.service.respond(id.clone(), request, answer).await.unwrap();

    // The same turn goes on.
    assert_eq!(run.await.unwrap().unwrap().content, "respondida");
    let sent = setup.answered();
    assert_eq!(sent["response"]["request_id"], "req_q1");
    let sent = &sent["response"]["response"];
    assert_eq!(sent["behavior"], "allow");
    // With what it asked, as recorded from the real one.
    assert_eq!(sent["updatedInput"]["questions"][0]["question"], asked[0].text.as_str());
    assert_eq!(
        sent["updatedInput"]["answers"],
        serde_json::json!({"Which database should I use?": "PostgreSQL"})
    );
    assert_eq!(
        setup.rows(&id).await,
        ["Answered · Which database should I use? · PostgreSQL"]
    );
}

#[tokio::test]
async fn hu31_ca2_several_answers_are_sent_as_chosen_and_written() {
    let setup = setup();
    let id = setup.conversation().await;
    let (run, mut events) = setup.start(&id, "varias");
    let (request, asked) = questions(&mut events).await;
    assert_eq!([asked[0].multiple, asked[1].multiple], [false, true]);

    // What does not answer every question is refused, and the request still waits.
    for wrong in [
        choices(&[]),
        choices(&[&["SQLite"]]),
        choices(&[&["SQLite"], &[]]),
        choices(&[&["SQLite"], &["   "]]),
        choices(&[&["SQLite", "PostgreSQL"], &["Lint"]]),
        Answer::Approve,
        Answer::Decline,
    ] {
        let refused = setup.service.respond(id.clone(), request.clone(), wrong).await;
        assert_eq!(refused.unwrap_err().kind, "validation");
        assert_eq!(setup.read("answers"), "");
    }
    let answer = choices(&[&["a file, please"], &["Lint", "Test", "my own"]]);
    setup.service.respond(id.clone(), request.clone(), answer.clone()).await.unwrap();
    // Once at most.
    assert!(setup.service.respond(id.clone(), request, answer).await.is_err());

    assert_eq!(run.await.unwrap().unwrap().content, "respondida");
    assert_eq!(setup.read("answers").lines().count(), 1);
    assert_eq!(
        setup.answered()["response"]["response"]["updatedInput"]["answers"],
        serde_json::json!({
            "Which database should I use?": "a file, please",
            "Which checks?": "Lint, Test, my own",
        })
    );
    assert_eq!(
        setup.rows(&id).await,
        [
            "Answered · Which database should I use? · a file, please",
            "Answered · Which checks? · Lint, Test, my own",
        ]
    );
}

#[tokio::test]
async fn hu31_ca3_a_skipped_question_is_told_and_the_turn_goes_on() {
    let setup = setup();
    let id = setup.conversation().await;
    let (run, mut events) = setup.start(&id, "pregunta");
    let (request, _) = questions(&mut events).await;

    setup.service.respond(id.clone(), request, Answer::Skip).await.unwrap();

    assert_eq!(run.await.unwrap().unwrap().content, "omitida");
    let sent = &setup.answered()["response"]["response"];
    assert_eq!(sent["behavior"], "deny");
    assert_eq!(sent["message"], "The user skipped this question.");
    assert_eq!(setup.rows(&id).await, ["Skipped · Which database should I use?"]);
}

#[tokio::test]
async fn hu31_a_question_that_cannot_be_shown_is_a_failed_tool() {
    let setup = setup();
    let id = setup.conversation().await;
    for prompt in ["vacia", "rechazada"] {
        let (reply, events) = setup.send(&id, prompt).await;
        reply.unwrap();
        assert!(!events.iter().any(|event| matches!(event, AgentEvent::Question { .. })));
        assert_eq!(setup.rows(&id).await, ["Used AskUserQuestion · failed"], "{prompt}");
    }
}

#[tokio::test]
async fn hu31_ca4_a_request_says_which_subagent_makes_it() {
    let setup = setup();
    let id = setup.conversation().await;
    let (run, mut events) = setup.start(&id, "encarga");
    let known = |description: Option<&str>| {
        Some(Subagent {
            description: description.map(str::to_owned),
        })
    };
    for from in [known(Some("Review the tests")), known(None), None] {
        let request = loop {
            if let AgentEvent::Approval {
                id,
                detail,
                subagent,
                ..
            } = events.recv().await.unwrap()
            {
                assert_eq!(detail, "cargo test");
                assert_eq!(subagent, from);
                break id;
            }
        };
        let allow = from != known(Some("Review the tests"));
        setup.service.respond(id.clone(), request, allow).await.unwrap();
    }
    run.await.unwrap().unwrap();
    // What a subagent does has no row, but what I declined has, and what I approved (HU #32 CA2).
    assert_eq!(
        setup.rows(&id).await,
        ["Review the tests · Done", "Declined · cargo test", "Ran 2 commands"]
    );

    // One of the agent itself says nothing.
    let (run, mut events) = setup.start(&id, "permiso");
    loop {
        if let AgentEvent::Approval { subagent, .. } = events.recv().await.unwrap() {
            assert_eq!(subagent, None);
            break;
        }
    }
    setup.service.cancel(id, |_| {}).await.unwrap();
    assert!(run.await.unwrap().is_err());
}

#[tokio::test]
async fn hu32_ca2_what_i_approved_and_declined_says_so_after_a_restart() {
    for (prompt, allow, expected) in [
        ("permiso", true, vec![("touch a.txt && echo ok", "salida", true)]),
        ("permiso", false, vec![("touch a.txt && echo ok", "salida", false)]),
        // The three of the subagent.
        ("encarga", true, vec![("cargo test", "interno", true); 3]),
    ] {
        let mut setup = setup();
        let id = setup.conversation().await;
        let (run, mut events) = setup.start(&id, prompt);
        for _ in &expected {
            let (request, ..) = approval(&mut events).await;
            setup.service.respond(id.clone(), request, allow).await.unwrap();
        }
        run.await.unwrap().unwrap();
        setup.service = service(&setup.db, &setup.bin, &setup.data);

        let turn = setup.service.thread(id).await.unwrap().turns.pop().unwrap();
        let mut found = Vec::new();
        for entry in activity::entries(&turn, None) {
            let activity::Entry::Row(row) = entry else { continue };
            if row.kind == activity::Kind::Subagent {
                continue;
            }
            assert_eq!(row.state == activity::State::Declined, !allow);
            let details = activity::details(&turn, &row).into_iter();
            found.extend(details.map(|it| (it.title, it.output.unwrap(), it.approved)));
        }
        assert_eq!(found, expected, "{prompt} {allow}");
    }
}

#[tokio::test]
async fn hu31_ca6_what_waits_when_the_agent_dies_expires_but_not_when_i_stop() {
    let setup = setup();
    let id = setup.conversation().await;
    let (run, mut events) = setup.start(&id, "cae");
    let (request, ..) = approval(&mut events).await;
    std::fs::write(setup.bin.path().join("die"), "").unwrap();
    run.await.unwrap().unwrap_err();
    let turn = setup.service.thread(id.clone()).await.unwrap().turns.pop().unwrap();
    assert_eq!(turn.status, MessageStatus::Failed);
    assert_eq!(turn.requests.len(), 1);
    let late = setup.service.respond(id.clone(), request, true).await;
    assert_eq!(late.unwrap_err().message, "Claude is not waiting any more");
    assert_eq!(setup.read("answers"), "");

    let (run, mut events) = setup.start(&id, "pregunta");
    let (request, _) = questions(&mut events).await;
    setup.service.cancel(id.clone(), |_| {}).await.unwrap();
    run.await.unwrap().unwrap_err();
    let turn = setup.service.thread(id.clone()).await.unwrap().turns.pop().unwrap();
    assert!(turn.requests.is_empty());
    assert!(setup.service.respond(id, request, Answer::Skip).await.is_err());
}

#[tokio::test]
async fn hu31_ca7_nothing_is_approved_once_the_request_was_withdrawn_or_the_turn_stopped() {
    let setup = setup();
    let id = setup.conversation().await;
    let (run, mut events) = setup.start(&id, "retira");
    let (request, ..) = approval(&mut events).await;
    std::fs::write(setup.bin.path().join("withdraw"), "").unwrap();
    while !matches!(events.recv().await.unwrap(), AgentEvent::AttentionResolved { .. }) {}
    let late = setup.service.respond(id.clone(), request, true).await;
    assert_eq!(late.unwrap_err().message, "Claude is not waiting any more");
    std::fs::write(setup.bin.path().join("go"), "").unwrap();
    run.await.unwrap().unwrap();
    assert_eq!(setup.read("answers"), "");

    // I stop it and then click: only the interrupt reaches Claude.
    let (run, mut events) = setup.start(&id, "permiso");
    let (request, ..) = approval(&mut events).await;
    let (stopped, late) = tokio::join!(
        biased;
        setup.service.cancel(id.clone(), |_| {}),
        setup.service.respond(id.clone(), request, true),
    );
    stopped.unwrap();
    assert!(late.is_err());
    run.await.unwrap().unwrap_err();
    assert!(!setup.read("answers").contains("allow"), "{}", setup.read("answers"));
}

/// The processes that ran for the thread's messages, in order.
fn processes(setup: &Setup) -> Vec<String> {
    setup.read("pids").lines().map(str::to_owned).collect()
}

fn arguments(setup: &Setup) -> Vec<String> {
    let log = setup.read("log");
    log.lines().filter(|line| line.starts_with("args")).map(str::to_owned).collect()
}

fn model(id: &str) -> Option<AgentModelChoice> {
    Some(AgentModelChoice {
        provider_id: "claude".into(),
        model_id: id.into(),
        variant: None,
    })
}

#[tokio::test]
async fn the_next_messages_go_to_the_same_process() {
    let setup = setup();
    let id = setup.conversation().await;
    for text in ["hola", "tareas", "retoma"] {
        let (reply, events) = setup.send(&id, text).await;
        assert_eq!(reply.unwrap().status, MessageStatus::Completed);
        let completed = events.iter().filter(|event| **event == AgentEvent::Completed);
        assert_eq!(completed.count(), 1);
    }
    assert_eq!(processes(&setup).len(), 1);
    assert_eq!(setup.read("prompts").lines().count(), 3);
    // It cannot wake up by itself, nor leave something running.
    assert!(setup.read("log").contains("env none 1 none 1"));

    setup.service.shutdown(Duration::from_secs(10)).await;
    setup.no_process_left(1).await;
}

#[tokio::test]
async fn another_model_or_folder_starts_another_process_once_the_last_one_is_gone() {
    let setup = setup();
    let id = setup.conversation().await;
    setup.send(&id, "hola").await.0.unwrap();
    let send = |choice, context| {
        setup.service.send_with_context(id.clone(), "hola".into(), choice, context, |_| {})
    };

    send(model("sonnet"), setup.context()).await.unwrap();
    send(model("sonnet"), None).await.unwrap();

    let runs = arguments(&setup);
    assert_eq!(runs.len(), 3);
    assert!(runs[1].contains("--resume") && runs[1].contains("--model sonnet"));
    let pids = processes(&setup);
    for pid in &pids[..2] {
        tokio::time::timeout(Duration::from_secs(1), gone(pid)).await.expect("it is gone");
    }
}

/// It ended by itself, as if it crashed or were killed: the message goes on in a new one.
#[tokio::test]
async fn a_process_that_is_gone_is_replaced_and_the_message_is_not_lost() {
    let setup = setup();
    let id = setup.conversation().await;
    setup.send(&id, "hola").await.0.unwrap();
    std::process::Command::new("/bin/kill").args(["-KILL", &processes(&setup)[0]]).status().unwrap();

    let (reply, events) = setup.send(&id, "hola").await;

    assert_eq!(reply.unwrap().content, "Hola mundo");
    assert!(!events.iter().any(|event| matches!(event, AgentEvent::Error { .. })));
    assert!(arguments(&setup)[1].contains("--resume"));
}

#[tokio::test]
async fn a_process_that_failed_or_was_stopped_is_not_used_again() {
    let setup = setup();
    let id = setup.conversation().await;
    let (reply, _) = setup.send(&id, "login").await;
    assert!(reply.is_err());
    let (run, mut events) = setup.start(&id, "lento");
    delta(&mut events).await;
    setup.service.cancel(id.clone(), |_| {}).await.unwrap();
    assert_eq!(run.await.unwrap().unwrap_err().kind, "cancelled");
    setup.no_process_left(2).await;
    setup.send(&id, "hola").await.0.unwrap();
    assert_eq!(processes(&setup).len(), 3);
}

/// Nobody would see what it does, nor answer it.
#[tokio::test]
async fn a_process_that_goes_on_by_itself_is_ended() {
    let setup = setup();
    let id = setup.conversation().await;
    let (reply, _) = setup.send(&id, "despierta").await;
    assert_eq!(reply.unwrap().content, "Hola mundo");
    setup.no_process_left(1).await;
}

#[tokio::test]
async fn the_permission_level_of_each_message_holds_in_the_same_process() {
    let setup = setup();
    let id = setup.conversation().await;
    for level in [PermissionLevel::FullAccess, PermissionLevel::AskFirst, PermissionLevel::FullAccess] {
        let context = PromptContext {
            permission: Some(level),
            ..setup.context().unwrap()
        };
        let (service, chat) = (setup.service.clone(), id.clone());
        let (sender, mut events) = mpsc::unbounded_channel();
        let run = tokio::spawn(async move {
            let emit = move |update: AgentNotification| {
                let _ = sender.send(update.event);
            };
            service.send_with_context(chat, "permiso".into(), None, Some(context), emit).await
        });
        let asks = level == PermissionLevel::AskFirst;
        if asks {
            let (request, ..) = approval(&mut events).await;
            setup.service.respond(id.clone(), request, false).await.unwrap();
        }
        let reply = run.await.unwrap().unwrap().content;
        assert!(reply.ends_with(if asks { "negado" } else { "permitido" }), "{reply}");
    }
    assert_eq!(processes(&setup).len(), 1);
}

/// A service whose `claude` waits `limit` for the next message, and at most `count` of them.
fn waiting(setup: &Setup, limit: Duration, count: usize) -> Arc<AgentService> {
    let scratch = setup.data.path().join("scratch");
    let claude = ClaudeAdapter::with_program(scratch, program(&setup.bin).into());
    let claude = claude.waiting(limit, count);
    Arc::new(AgentService::new(setup.db.clone(), Arc::new(claude)))
}

#[tokio::test]
async fn an_unused_process_ends_after_a_while_and_only_a_few_wait() {
    let mut setup = setup();
    setup.service = waiting(&setup, Duration::from_millis(200), 9);
    let id = setup.conversation().await;
    setup.send(&id, "hola").await.0.unwrap();
    setup.no_process_left(1).await;

    setup.service = waiting(&setup, Duration::from_secs(600), 1);
    let other = setup.conversation().await;
    setup.send(&id, "hola").await.0.unwrap();
    setup.send(&other, "hola").await.0.unwrap();
    let pids = processes(&setup);
    // The one that waited longest.
    tokio::time::timeout(Duration::from_secs(5), gone(&pids[1])).await.expect("it ends");
    setup.send(&other, "hola").await.0.unwrap();
    assert_eq!(processes(&setup).len(), 3);
}

#[tokio::test]
async fn a_deleted_thread_leaves_no_process() {
    let setup = setup();
    let id = setup.conversation().await;
    setup.send(&id, "hola").await.0.unwrap();
    setup.service.delete_conversation(id).await.unwrap();
    setup.no_process_left(1).await;
}

#[tokio::test]
async fn a_prepared_process_takes_the_first_message() {
    let setup = setup();
    let id = setup.conversation().await;
    let prepare = || setup.service.prepare(id.clone(), None, setup.context());
    prepare().await.unwrap();
    prepare().await.unwrap();
    setup.lines("ready", 1).await;
    assert_eq!(setup.read("prompts"), "", "nothing is sent for me");

    let (reply, _) = setup.send(&id, "hola").await;
    assert_eq!(reply.unwrap().content, "Hola mundo");
    prepare().await.unwrap();
    setup.send(&id, "hola").await.0.unwrap();
    assert_eq!(processes(&setup).len(), 1);

    // Not beside one that works.
    let (run, mut events) = setup.start(&id, "lento");
    delta(&mut events).await;
    prepare().await.unwrap();
    setup.service.cancel(id.clone(), |_| {}).await.unwrap();
    let _ = run.await.unwrap();
    setup.no_process_left(1).await;
}

/// Sent while it still starts: there are never two in one session.
#[tokio::test]
async fn a_message_right_after_preparing_waits_for_that_process() {
    let setup = setup();
    let id = setup.conversation().await;
    setup.service.prepare(id.clone(), None, setup.context()).await.unwrap();
    setup.send(&id, "hola").await.0.unwrap();
    assert_eq!(processes(&setup).len(), 1);
}

/// The session is gone: said once, as without preparing.
#[tokio::test]
async fn a_prepared_session_that_is_gone_starts_again_and_says_so() {
    let mut setup = setup();
    let id = setup.conversation().await;
    setup.send(&id, "hola").await.0.unwrap();
    let session = setup.service.get_session(id.clone()).await.unwrap().external_id;
    setup.service.shutdown(Duration::from_secs(10)).await;
    std::fs::remove_file(setup.bin.path().join(format!("session-{session}"))).unwrap();
    setup.service = service(&setup.db, &setup.bin, &setup.data);
    setup.service.prepare(id.clone(), None, setup.context()).await.unwrap();

    let (reply, events) = setup.send(&id, "hola").await;

    assert_eq!(reply.unwrap().content, "Hola mundo");
    let told = events.iter().filter(|event| matches!(event, AgentEvent::Status { .. }));
    assert_eq!(told.count(), 1);
}

/// `cargo test -p talo-core --test claude -- --ignored`: uses the real `claude` and your account.
#[tokio::test]
#[ignore = "uses the real Claude Code and its account"]
async fn real_claude_code_answers_asks_and_remembers() {
    let setup = setup();
    let claude = ClaudeAdapter::new(setup.data.path().join("scratch"));
    let setup = Setup {
        service: Arc::new(AgentService::new(setup.db.clone(), Arc::new(claude))),
        ..setup
    };
    let id = setup.conversation().await;
    let (run, mut events) = setup.start(
        &id,
        "Remember the word mango. Write hi to a.txt with the Write tool. Then run exactly this \
         Bash command: touch b.txt",
    );
    let (request, title, detail) = approval(&mut events).await;
    assert_eq!(
        (title.as_str(), detail.as_str()),
        ("Run this command?", "touch b.txt")
    );
    assert!(setup.repo.path().join("a.txt").exists());
    assert!(!setup.repo.path().join("b.txt").exists());
    setup
        .service
        .respond(id.clone(), request, true)
        .await
        .unwrap();
    run.await.unwrap().unwrap();
    assert!(setup.repo.path().join("b.txt").exists());

    let (run, mut events) = setup.start(&id, "Count from 1 to 400, one per line. No tools.");
    delta(&mut events).await;
    setup.service.cancel(id.clone(), |_| {}).await.unwrap();
    assert_eq!(run.await.unwrap().unwrap_err().kind, "cancelled");

    let (reply, _) = setup
        .send(&id, "Which word did I ask you to remember? Only the word.")
        .await;
    assert!(reply.unwrap().content.to_lowercase().contains("mango"));
}

#[tokio::test]
#[ignore = "uses the real Claude Code and its account"]
async fn hu31_real_claude_code_asks_and_says_who_does() {
    let setup = setup();
    let claude = ClaudeAdapter::new(setup.data.path().join("scratch"));
    let setup = Setup {
        service: Arc::new(AgentService::new(setup.db.clone(), Arc::new(claude))),
        ..setup
    };
    let id = setup.conversation().await;
    let (run, mut events) = setup.start(
        &id,
        "Use AskUserQuestion once to ask me exactly \"Which database should I use?\" with the \
         options SQLite and PostgreSQL. Then start one general-purpose subagent with the Agent \
         tool, with the description \"Review the tests\", whose only job is to run exactly this \
         Bash command once: touch c.txt",
    );
    let (request, asked) = questions(&mut events).await;
    assert_eq!(asked[0].options[1].label, "PostgreSQL");
    let answer = choices(&[&["PostgreSQL"]]);
    setup.service.respond(id.clone(), request, answer).await.unwrap();
    let request = loop {
        if let AgentEvent::Approval { id, subagent, .. } = events.recv().await.unwrap() {
            let description = Some("Review the tests".to_owned());
            assert_eq!(subagent, Some(Subagent { description }));
            break id;
        }
    };
    setup.service.respond(id.clone(), request, false).await.unwrap();
    // It may ask again.
    let again = tokio::spawn({
        let (service, id) = (setup.service.clone(), id.clone());
        async move {
            while let Some(event) = events.recv().await {
                if let AgentEvent::Approval { id: request, .. } = event {
                    let _ = service.respond(id.clone(), request, false).await;
                }
            }
        }
    });
    run.await.unwrap().unwrap();
    again.await.unwrap();
    assert!(!setup.repo.path().join("c.txt").exists());
    let rows = setup.rows(&id).await;
    let answered = "Answered · Which database should I use? · PostgreSQL";
    assert!(rows.iter().any(|row| row == answered), "{rows:?}");
    // It may add something to the command.
    let declined = |row: &String| row.starts_with("Declined · touch c.txt");
    assert!(rows.iter().any(declined), "{rows:?}");
}

/// How long the first text takes in a new process, in the one that waited, and in a prepared one.
#[tokio::test]
#[ignore = "talks to the real Claude Code"]
async fn real_claude_code_answers_sooner_in_a_process_that_waits() {
    let mut setup = setup();
    let real = |setup: &Setup| {
        let claude = ClaudeAdapter::new(setup.data.path().join("scratch"));
        Arc::new(AgentService::new(setup.db.clone(), Arc::new(claude)))
    };
    setup.service = real(&setup);
    let id = setup.conversation().await;
    setup.send(&id, "Remember the word mango. Reply only: ok").await.0.unwrap();
    for kind in ["waited", "new", "prepared", "waited", "new", "prepared"] {
        if kind != "waited" {
            setup.service.shutdown(Duration::from_secs(10)).await;
            setup.service = real(&setup);
        }
        if kind == "prepared" {
            setup.service.prepare(id.clone(), None, setup.context()).await.unwrap();
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
        let sent = std::time::Instant::now();
        let (run, mut events) = setup.start(&id, "Which word? Only the word.");
        delta(&mut events).await;
        println!("{kind}: {:?}", sent.elapsed());
        let reply = run.await.unwrap().unwrap();
        assert!(reply.content.to_lowercase().contains("mango"));
    }
}
