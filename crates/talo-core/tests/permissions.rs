//! HU #34: how much each thread's agent may do without asking, against `fixtures/fake-claude.sh`.
//! The last tests talk to the real `claude` and only run when asked to.

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use rusqlite::Connection;
use talo_core::Core;
use talo_core::agents::PermissionLevel::{self, AcceptEdits, AskFirst, FullAccess};
use talo_core::agents::claude::ClaudeAdapter;
use talo_core::agents::{AgentEvent, Answer, PromptAttachments, PromptContext};
use talo_core::database::Database;
use talo_core::errors::AppResult;
use talo_core::models::{Message, NewConversation};
use talo_core::services::agent::AgentService;
use talo_core::services::persistence;
use tempfile::{TempDir, tempdir};
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};
use tokio::task::JoinHandle;
use tokio::time::timeout;

const LONG: Duration = Duration::from_secs(120);

struct Setup {
    db: Database,
    service: Arc<AgentService>,
    bin: TempDir,
    data: TempDir,
    repo: TempDir,
}

fn setup() -> Setup {
    let (bin, data, repo) = (tempdir().unwrap(), tempdir().unwrap(), tempdir().unwrap());
    let program = bin.path().join("claude");
    let fake = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/fake-claude.sh");
    std::fs::copy(fake, &program).unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
    let db = Database::initialize(data.path()).unwrap();
    let claude = ClaudeAdapter::with_program(data.path().join("scratch"), program.into());
    Setup {
        service: Arc::new(AgentService::new(db.clone(), Arc::new(claude))),
        db,
        bin,
        data,
        repo,
    }
}

type Run = (JoinHandle<AppResult<Message>>, UnboundedReceiver<AgentEvent>);

impl Setup {
    /// With the real `claude`.
    fn real(self) -> Self {
        let claude = ClaudeAdapter::new(self.data.path().join("scratch"));
        let service = Arc::new(AgentService::new(self.db.clone(), Arc::new(claude)));
        Self { service, ..self }
    }

    fn thread(&self, permission: PermissionLevel) -> String {
        let new = NewConversation {
            title: "Chat".into(),
            permission,
            ..NewConversation::default()
        };
        persistence::insert_conversation(&self.db, new, None).unwrap().id
    }

    fn repo(&self) -> PathBuf {
        self.repo.path().canonicalize().unwrap()
    }

    /// Sends in the repo with the level of the thread, or with another.
    fn start(&self, id: &str, text: &str, permission: Option<PermissionLevel>) -> Run {
        let (sender, events) = unbounded_channel();
        let service = self.service.clone();
        let context = PromptContext {
            directory: Some(self.repo.path().to_str().unwrap().to_owned()),
            permission,
            ..PromptContext::default()
        };
        let (id, text) = (id.to_owned(), text.to_owned());
        let run = tokio::spawn(async move {
            service
                .send_with_context(id, text, None, Some(context), move |update| {
                    let _ = sender.send(update.event);
                })
                .await
        });
        (run, events)
    }

    /// Sends, answers each card with `answer`, and gives the cards and the reply.
    async fn send(&self, level: PermissionLevel, text: &str, answer: bool) -> (Vec<String>, String) {
        let id = self.thread(level);
        let (run, mut events) = self.start(&id, text, None);
        let mut cards = Vec::new();
        while let Some(event) = timeout(LONG, events.recv()).await.expect("the run ends") {
            if let AgentEvent::Approval { id: request, detail, .. } = event {
                cards.push(detail);
                self.service.respond(id.clone(), request, answer).await.unwrap();
            }
        }
        (cards, run.await.unwrap().unwrap().content)
    }

    fn write(&self, file: &str, text: &str) {
        std::fs::write(self.bin.path().join(file), text).unwrap();
    }
}

/// The next card: its request and what it shows.
async fn card(events: &mut UnboundedReceiver<AgentEvent>) -> (String, String) {
    let next = async {
        loop {
            match events.recv().await.expect("the run goes on") {
                AgentEvent::Approval { id, detail, .. } => return (id, detail),
                _ => continue,
            }
        }
    };
    timeout(LONG, next).await.expect("Claude asks")
}

#[tokio::test]
async fn ca2_ca3_ca4_each_level_asks_for_what_it_says() {
    for (level, asks_edit, asks_command) in [
        (AskFirst, true, true),
        (AcceptEdits, false, true),
        (FullAccess, false, false),
    ] {
        let setup = setup();
        let notes = setup.repo().join("notes.txt");
        let (cards, reply) = setup.send(level, "ejemplo", true).await;
        let mut expected = Vec::new();
        expected.extend(asks_edit.then(|| format!("{}\n\nok", notes.display())));
        expected.extend(asks_command.then(|| "cargo test".to_owned()));
        assert_eq!(cards, expected, "{level}");
        assert_eq!(reply, "permitido permitido", "{level}");
        assert_eq!(std::fs::read_to_string(notes).unwrap(), "ok");
    }
}

#[tokio::test]
async fn ca3_with_ask_first_the_file_only_changes_after_approve() {
    let setup = setup();
    let notes = setup.repo().join("notes.txt");
    let id = setup.thread(AskFirst);
    for (approve, exists) in [(false, false), (true, true)] {
        let (run, mut events) = setup.start(&id, "ejemplo", None);
        let (request, _) = card(&mut events).await;
        assert!(!notes.exists());
        setup.service.respond(id.clone(), request, approve).await.unwrap();
        let (request, _) = card(&mut events).await;
        assert_eq!(notes.exists(), exists);
        setup.service.respond(id.clone(), request, false).await.unwrap();
        run.await.unwrap().unwrap();
    }
}

#[tokio::test]
async fn ca2_ca4_outside_the_folder_and_sensitive_paths() {
    let setup = setup();
    let outside = tempdir().unwrap();
    let paths = [
        setup.repo().join(".git/config"),
        setup.repo().join(".claude/settings.json"),
        setup.repo().join("CLAUDE.md"),
        outside.path().join(".zshrc"),
    ];
    for path in paths {
        let edit = format!("edita:{}", path.display());
        for level in PermissionLevel::ALL {
            let (cards, reply) = setup.send(level, &edit, false).await;
            let asked = level != FullAccess;
            assert_eq!(cards.len(), usize::from(asked), "{level} {edit}");
            assert_eq!(reply, if asked { "negado" } else { "permitido" });
        }
    }
    // What Claude Code marks as special, and any other tool.
    for (text, asked) in [("sensible", true), ("externa", true)] {
        let (cards, _) = setup.send(AcceptEdits, text, false).await;
        assert_eq!(!cards.is_empty(), asked, "{text}");
        assert!(setup.send(FullAccess, text, false).await.0.is_empty(), "{text}");
    }
}

#[tokio::test]
async fn ca1_ca4_the_users_ask_rules_count_at_every_level() {
    let setup = setup();
    for level in PermissionLevel::ALL {
        for text in ["regla de comando", "regla de archivo", "gancho"] {
            let (cards, reply) = setup.send(level, text, false).await;
            assert_eq!((cards.len(), &*reply), (1, "negado"), "{level} {text}");
        }
    }
    // Claude Code does not say that a rule is for one of several commands: with rules, what may have
    // one is asked.
    for (rules, asked) in [(None, false), (Some(""), false), (Some("\"Bash(touch:*)\""), true)] {
        if let Some(rules) = rules {
            setup.write("rules", rules);
        }
        let (cards, _) = setup.send(FullAccess, "varios comandos", false).await;
        assert_eq!(!cards.is_empty(), asked, "{rules:?}");
        let (cards, _) = setup.send(FullAccess, "comandos sin regla", false).await;
        assert!(cards.is_empty(), "{rules:?}");
    }
    // It could not say whether there are rules.
    setup.write("no-settings", "");
    let (cards, _) = setup.send(FullAccess, "varios comandos", false).await;
    assert_eq!(cards.len(), 1);
}

#[tokio::test]
async fn ca5_questions_wait_for_the_user_with_full_access() {
    let setup = setup();
    let id = setup.thread(FullAccess);
    let (run, mut events) = setup.start(&id, "pregunta", None);
    let request = loop {
        let event = timeout(LONG, events.recv()).await.expect("Claude asks");
        if let AgentEvent::Question { id, .. } = event.expect("the run goes on") {
            break id;
        }
    };
    assert!(!run.is_finished());
    assert!(!setup.bin.path().join("answers").exists(), "nothing is answered for me");
    let answer = Answer::Choices(vec![vec!["SQLite".into()]]);
    setup.service.respond(id, request, answer).await.unwrap();
    assert_eq!(run.await.unwrap().unwrap().content, "respondida");

    // Any tool that needs the user.
    let (cards, _) = setup.send(FullAccess, "atendida", false).await;
    assert_eq!(cards.len(), 1);
}

#[tokio::test]
async fn ca6_a_run_keeps_the_level_it_started_with() {
    let setup = setup();
    setup.write("slow-second", "");
    for (from, to) in [(AskFirst, FullAccess), (FullAccess, AskFirst)] {
        let _ = std::fs::remove_file(setup.bin.path().join("second"));
        let (id, other) = (setup.thread(from), setup.thread(from));
        let (run, mut events) = setup.start(&id, "ejemplo", None);
        let waiting = if from == AskFirst {
            Some(card(&mut events).await.0)
        } else {
            let edited = async {
                while !setup.repo().join("notes.txt").exists() {
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            };
            timeout(LONG, edited).await.expect("it is not asked");
            None
        };
        setup.db.choose_permission(&id, to).unwrap();
        if let Some(request) = waiting {
            tokio::time::sleep(Duration::from_millis(100)).await;
            assert!(!run.is_finished(), "its card still waits");
            setup.service.respond(id.clone(), request, true).await.unwrap();
        }
        setup.write("second", "");
        if from == AskFirst {
            let (request, detail) = card(&mut events).await;
            assert_eq!(detail, "cargo test");
            setup.service.respond(id.clone(), request, true).await.unwrap();
        }
        assert_eq!(run.await.unwrap().unwrap().content, "permitido permitido");
        while let Some(event) = events.recv().await {
            assert!(!matches!(event, AgentEvent::Approval { .. }), "{event:?}");
        }

        // From the next message on, and only in that thread.
        for (id, level) in [(&id, to), (&other, from)] {
            assert_eq!(setup.db.get_conversation(id).unwrap().permission, level);
            let (run, mut events) = setup.start(id, "permiso", None);
            if level == AskFirst {
                let (request, _) = card(&mut events).await;
                setup.service.respond(id.clone(), request, true).await.unwrap();
            }
            assert_eq!(run.await.unwrap().unwrap().content, "Voy a probar.\n\npermitido");
        }
        std::fs::remove_file(setup.repo().join("notes.txt")).unwrap();
    }
}

#[tokio::test]
async fn ca6_a_message_goes_with_the_level_it_is_sent_with() {
    let setup = setup();
    // The one stored may be about to change.
    let id = setup.thread(FullAccess);
    let (run, mut events) = setup.start(&id, "permiso", Some(AskFirst));
    let (request, _) = card(&mut events).await;
    setup.service.respond(id.clone(), request, true).await.unwrap();
    run.await.unwrap().unwrap();

    // Without a context, the stored one counts.
    let id = setup.thread(AskFirst);
    let service = setup.service.clone();
    let (sender, mut events) = unbounded_channel();
    let thread = id.clone();
    let run = tokio::spawn(async move {
        let emit = move |update: talo_core::services::agent::AgentNotification| {
            let _ = sender.send(update.event);
        };
        service.send(thread, "ejemplo".into(), None, emit).await
    });
    for _ in 0..2 {
        let (request, _) = card(&mut events).await;
        setup.service.respond(id.clone(), request, false).await.unwrap();
    }
    run.await.unwrap().unwrap();
}

#[test]
fn a_message_sent_to_the_agent_without_a_level_asks_first() {
    assert_eq!(PromptAttachments::default().permission, AskFirst);
}

#[tokio::test]
async fn a_stopped_run_with_full_access_does_nothing_more() {
    let setup = setup();
    let id = setup.thread(FullAccess);
    let (run, mut events) = setup.start(&id, "tarde", None);
    while !matches!(events.recv().await.unwrap(), AgentEvent::Delta { .. }) {}
    setup.service.cancel(id, |_| {}).await.unwrap();
    assert_eq!(run.await.unwrap().unwrap_err().kind, "cancelled");
    let answers = std::fs::read_to_string(setup.bin.path().join("answers")).unwrap();
    assert!(answers.contains("interrupt"), "{answers}");
    assert!(!answers.contains("allow"), "{answers}");
}

#[tokio::test]
async fn ca6_ca7_the_level_is_kept_and_is_not_activity() {
    let dir = tempdir().unwrap();
    let core = Core::initialize(dir.path().into()).unwrap();
    let new = |permission| NewConversation {
        title: "Chat".into(),
        permission,
        ..NewConversation::default()
    };
    assert_eq!(NewConversation::default().permission, AcceptEdits);
    let mut threads = Vec::new();
    for level in PermissionLevel::ALL {
        let thread = core.create(new(level)).await.unwrap();
        assert_eq!(thread.permission, level);
        threads.push(thread);
    }
    core.choose_permission(threads[0].id.clone(), FullAccess).await.unwrap();
    drop(core);

    let core = Core::initialize(dir.path().into()).unwrap();
    let listed = core.list_conversations(None).await.unwrap();
    let found = |id: &str| listed.iter().find(|thread| thread.id == id).unwrap();
    let levels = threads.iter().map(|thread| found(&thread.id).permission);
    assert_eq!(levels.collect::<Vec<_>>(), [FullAccess, AcceptEdits, FullAccess]);
    assert_eq!(found(&threads[0].id).updated_at, threads[0].updated_at);

    let missing = uuid::Uuid::new_v4().to_string();
    let missing = core.choose_permission(missing, AskFirst).await;
    assert_eq!(missing.unwrap_err().kind, "not_found");
    let invalid = core.choose_permission("not an id".into(), AskFirst).await;
    assert_eq!(invalid.unwrap_err().kind, "validation");
}

#[tokio::test]
async fn ca7_ca8_an_older_thread_accepts_edits_and_an_unreadable_level_asks_first() {
    let dir = tempdir().unwrap();
    let db = Database::initialize(dir.path()).unwrap();
    let id = db.create_conversation(None, "Old").unwrap().id;
    let connection = Connection::open(dir.path().join("talo.db")).unwrap();
    for (stored, level) in [
        ("NULL", AcceptEdits),
        ("'accept_edits'", AcceptEdits),
        ("'full_access'", FullAccess),
        ("'plan'", AskFirst),
        ("''", AskFirst),
        ("x'ff'", AskFirst),
        ("7", AskFirst),
    ] {
        let update = format!("UPDATE conversations SET permission_level = {stored}");
        connection.execute(&update, []).unwrap();
        assert_eq!(db.get_conversation(&id).unwrap().permission, level, "{stored}");
        assert_eq!(db.list_conversations(None).unwrap()[0].permission, level, "{stored}");
    }
}

#[tokio::test]
async fn ca1_ca8_claude_has_every_level_and_opencode_none() {
    let dir = tempdir().unwrap();
    let core = Core::initialize(dir.path().into()).unwrap();
    assert_eq!(core.agents().permission_levels(Some("claude")), PermissionLevel::ALL);
    assert!(core.agents().permission_levels(Some("opencode")).is_empty());
    let shown = PermissionLevel::ALL.map(|level| format!("{level}: {}", level.description()));
    assert_eq!(
        shown,
        [
            "Ask first: Asks before commands and file changes",
            "Accept edits: Edits files in this folder; asks before commands",
            "Full access: Runs commands and edits any file without asking",
        ]
    );
}

/// `cargo test -p talo-core --test permissions -- --ignored`: the examples of the story.
#[tokio::test]
#[ignore = "uses the real Claude Code and its account"]
async fn real_claude_code_does_what_each_level_says() {
    for (level, asked) in [(AskFirst, 2), (AcceptEdits, 1), (FullAccess, 0)] {
        let setup = setup().real();
        let (cards, _) = setup
            .send(
                level,
                "Create notes.txt with the text ok with the Write tool and then run exactly this \
                 Bash command: mkdir -p made && cargo --version > version.txt",
                true,
            )
            .await;
        println!("{level}: {cards:#?}");
        assert_eq!(cards.len(), asked, "{level}: {cards:?}");
        let notes = std::fs::read_to_string(setup.repo().join("notes.txt")).unwrap();
        assert_eq!(notes.trim(), "ok");
        assert!(setup.repo().join("made").is_dir());
    }
}

/// The rules are those of a project's settings.
#[tokio::test]
#[ignore = "uses the real Claude Code and its account"]
async fn real_claude_code_rules_count_with_full_access() {
    let setup = setup().real();
    let settings = r#"{"permissions":{"ask":["Bash(touch:*)"],"deny":["Bash(chmod:*)"]}}"#;
    std::fs::create_dir(setup.repo().join(".claude")).unwrap();
    std::fs::write(setup.repo().join(".claude/settings.json"), settings).unwrap();
    for (command, asked, made) in [
        ("mkdir one && touch one/a", 1, "one"),
        ("mkdir two && mkdir two/b", 0, "two"),
        ("mkdir three && chmod 700 three", 0, "three"),
    ] {
        let text = format!("Run exactly this with one Bash call, and nothing else: {command}");
        let (cards, reply) = setup.send(FullAccess, &text, false).await;
        println!("{command}: {cards:?} {reply}");
        assert_eq!(cards.len(), asked, "{command}: {cards:?}");
        assert_eq!(setup.repo().join(made).exists(), made == "two", "{command}");
    }
}
