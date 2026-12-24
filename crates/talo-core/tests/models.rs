//! HU #33: the models of Claude Code, the one chosen for each thread and what reaches `claude`,
//! against `fixtures/fake-claude.sh`.

use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::Arc;

use rusqlite::Connection;
use talo_core::Core;
use talo_core::agents::claude::ClaudeAdapter;
use talo_core::agents::{AgentModelChoice, MODELS_UNKNOWN};
use talo_core::database::Database;
use talo_core::errors::AppResult;
use talo_core::models::{Message, NewConversation};
use talo_core::services::agent::AgentService;
use talo_core::services::persistence;
use tempfile::{TempDir, tempdir};

struct Setup {
    db: Database,
    service: AgentService,
    bin: TempDir,
    _data: TempDir,
}

fn setup() -> Setup {
    let (bin, data) = (tempdir().unwrap(), tempdir().unwrap());
    let program = bin.path().join("claude");
    let fake = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/fake-claude.sh");
    std::fs::copy(fake, &program).unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
    let db = Database::initialize(data.path()).unwrap();
    let claude = ClaudeAdapter::with_program(data.path().join("scratch"), program.into());
    Setup {
        service: AgentService::new(db.clone(), Arc::new(claude)),
        db,
        bin,
        _data: data,
    }
}

fn choice(model: &str, effort: Option<&str>) -> AgentModelChoice {
    AgentModelChoice {
        provider_id: "claude".into(),
        model_id: model.into(),
        variant: effort.map(str::to_owned),
    }
}

impl Setup {
    fn thread(&self) -> String {
        let thread = persistence::create_conversation(&self.db, None, "Chat".into());
        thread.unwrap().id
    }

    async fn send(&self, id: &str, model: Option<AgentModelChoice>) -> AppResult<Message> {
        self.service
            .send(id.to_owned(), "hola".into(), model, |_| {})
            .await
    }

    fn read(&self, file: &str) -> String {
        std::fs::read_to_string(self.bin.path().join(file)).unwrap_or_default()
    }

    /// The arguments of the last turn.
    fn last_turn(&self) -> String {
        let log = self.read("log");
        let mut turns = log.lines().filter(|line| line.starts_with("args "));
        turns.next_back().unwrap_or_default().to_owned()
    }
}

#[tokio::test]
async fn ca1_the_models_are_claudes_in_its_order_without_its_default() {
    let setup = setup();
    let models = setup.service.models_of(Some("claude")).await.unwrap();
    let read: Vec<_> = models
        .iter()
        .map(|model| (model.model_id.as_str(), model.name.as_str(), model.variants.join(" ")))
        .collect();
    assert_eq!(
        read,
        [
            ("sonnet", "Sonnet", "low medium high".to_owned()),
            ("opus", "Opus", "low xhigh turbo".to_owned()),
            ("claude-haiku-4-5", "Haiku 4.5", String::new()),
        ]
    );
    assert!(models.iter().all(|model| model.provider_id == "claude"));
    assert!(setup.service.picks_models(None));
}

#[tokio::test]
async fn the_models_that_claude_leaves_out_of_its_short_list_are_older() {
    let setup = setup();
    let models = r#"{"value":"opus","displayName":"Opus 5.6"},
        {"value":"claude-opus-5","displayName":"Opus 5","overflow":true}"#;
    std::fs::write(setup.bin.path().join("models"), models.replace('\n', "")).unwrap();
    let models = setup.service.models_of(Some("claude")).await.unwrap();
    let read: Vec<_> = models.iter().map(|model| (model.name.as_str(), model.older)).collect();
    assert_eq!(read, [("Opus 5.6", false), ("Opus 5", true)]);
}

#[tokio::test]
async fn the_models_are_asked_for_once_without_a_turn_nor_the_users_hooks() {
    let setup = setup();
    let (first, second) = tokio::join!(setup.service.models(), setup.service.models());
    assert_eq!(first.unwrap(), second.unwrap());
    let thread = setup.thread();
    for _ in 0..2 {
        setup.send(&thread, Some(choice("sonnet", None))).await.unwrap();
    }
    let asked = setup.read("asked");
    assert_eq!(asked.lines().count(), 1, "{asked}");
    assert!(asked.contains(r#"{"disableAllHooks":true}"#), "{asked}");
    assert!(asked.contains("--strict-mcp-config --no-session-persistence"), "{asked}");
    assert_eq!(setup.read("prompts").lines().count(), 2);
}

#[tokio::test]
async fn ca5_the_choice_reaches_claude_and_the_default_passes_nothing() {
    let setup = setup();
    let thread = setup.thread();
    setup.send(&thread, Some(choice("sonnet", Some("high")))).await.unwrap();
    let turn = setup.last_turn();
    assert!(turn.ends_with("--model sonnet --effort high"), "{turn}");

    setup.send(&thread, Some(choice("claude-haiku-4-5", None))).await.unwrap();
    let turn = setup.last_turn();
    assert!(turn.ends_with("--model claude-haiku-4-5"), "{turn}");

    setup.send(&thread, None).await.unwrap();
    let turn = setup.last_turn();
    assert!(!turn.contains("--model") && !turn.contains("--effort"), "{turn}");
}

#[tokio::test]
async fn ca7_without_the_list_messages_still_go_and_it_can_be_asked_again() {
    let setup = setup();
    let missing = setup.bin.path().join("no-models");
    std::fs::write(&missing, "").unwrap();
    assert_eq!(setup.service.models().await.unwrap_err().kind, MODELS_UNKNOWN);

    let thread = setup.thread();
    setup.send(&thread, None).await.unwrap();
    // Claude itself says if it does not have it.
    setup.send(&thread, Some(choice("sonnet", Some("high")))).await.unwrap();
    assert!(setup.last_turn().ends_with("--model sonnet --effort high"));

    std::fs::remove_file(missing).unwrap();
    assert_eq!(setup.service.models().await.unwrap().len(), 3);
}

#[tokio::test]
async fn ca7_an_answer_that_is_not_a_list_is_a_failure() {
    let setup = setup();
    std::fs::write(setup.bin.path().join("models"), "]}, not json").unwrap();
    assert_eq!(setup.service.models().await.unwrap_err().kind, MODELS_UNKNOWN);
}

#[tokio::test]
async fn ca8_a_model_or_level_that_is_gone_sends_nothing() {
    let setup = setup();
    let thread = setup.thread();
    for gone in [
        choice("retired", None),
        choice("sonnet", Some("max")),
        choice("claude-haiku-4-5", Some("low")),
    ] {
        let error = setup.send(&thread, Some(gone)).await.unwrap_err();
        assert_eq!(error.message, "Selected Claude model is no longer available");
    }
    assert_eq!(setup.read("prompts"), "");
    assert!(persistence::list_messages(&setup.db, thread).unwrap().is_empty());
}

#[tokio::test]
async fn ca6_each_thread_keeps_its_choice_after_a_restart_and_it_is_not_activity() {
    let dir = tempdir().unwrap();
    let core = Core::initialize(dir.path().into()).unwrap();
    let sonnet = Some(choice("sonnet", Some("high")));
    let new = NewConversation {
        title: "B".into(),
        model: sonnet.clone(),
        ..NewConversation::default()
    };
    let a = core.create_conversation(None, "A".into(), None).await.unwrap();
    let b = core.create(new).await.unwrap();
    assert_eq!((a.model, &b.model), (None, &sonnet));

    core.choose_model(a.id.clone(), sonnet.clone()).await.unwrap();
    core.choose_model(b.id.clone(), None).await.unwrap();
    drop(core);
    let core = Core::initialize(dir.path().into()).unwrap();
    let read = core.get_conversation(a.id.clone()).await.unwrap();
    assert_eq!((read.model, read.updated_at), (sonnet, a.updated_at));
    // What answered is another thing.
    assert_eq!(read.last_model_id, None);
    assert_eq!(core.get_conversation(b.id).await.unwrap().model, None);

    let missing = core.choose_model(uuid::Uuid::new_v4().to_string(), None).await;
    assert_eq!(missing.unwrap_err().kind, "not_found");
}

#[tokio::test]
async fn ca6_a_version_8_database_opens_with_no_model_chosen() {
    let dir = tempdir().unwrap();
    let connection = Connection::open(dir.path().join("talo.db")).unwrap();
    for migration in [
        include_str!("../src/database/migrations/001_core.sql"),
        include_str!("../src/database/migrations/002_external_sessions.sql"),
        include_str!("../src/database/migrations/003_message_streaming_order.sql"),
        include_str!("../src/database/migrations/004_conversation_model.sql"),
        include_str!("../src/database/migrations/005_conversation_branch.sql"),
        include_str!("../src/database/migrations/006_seen_results.sql"),
        include_str!("../src/database/migrations/007_organized_threads.sql"),
        include_str!("../src/database/migrations/008_saved_turns.sql"),
    ] {
        connection.execute_batch(migration).unwrap();
    }
    connection
        .execute_batch(
            "PRAGMA user_version = 8;
             INSERT INTO conversations VALUES
               ('t', NULL, 'T', 'a', 'b', 'claude', 'opus', '/dev/api', 'main', 3, 'c', NULL);",
        )
        .unwrap();
    drop(connection);
    for _ in 0..2 {
        let core = Core::initialize(dir.path().into()).unwrap();
        let [thread] = &core.list_conversations(None).await.unwrap()[..] else {
            panic!("one thread");
        };
        assert_eq!(thread.model, None);
        assert_eq!(thread.last_model_id.as_deref(), Some("opus"));
        assert_eq!(thread.pinned_at.as_deref(), Some("c"));
        assert_eq!(thread.branch.as_deref(), Some("main"));
    }
}
