//! HU #4: the agents that run in a terminal, what runs for each one, and their threads in the database.

use std::process::Command;

use talo_core::Core;
use talo_core::models::{Placement, TerminalEnd};
use talo_core::services::thread_state::{Activity, Section, State, TerminalState};
use talo_core::terminal_agents::{self, Catalog, TerminalAgent};
use tempfile::{TempDir, tempdir};

fn names(catalog: &Catalog) -> Vec<&str> {
    catalog.agents.iter().map(|agent| agent.name.as_str()).collect()
}

fn agent(id: &str, command: &[&str]) -> TerminalAgent {
    TerminalAgent {
        id: id.into(),
        name: "Codex".into(),
        command: command.iter().map(|word| (*word).to_owned()).collect(),
    }
}

fn repository() -> (TempDir, String) {
    let folder = tempdir().unwrap();
    let git = Command::new("git").args(["init", "-q"]).current_dir(folder.path()).status();
    assert!(git.unwrap().success());
    // As git says it: `/private/var`.
    let path = folder.path().canonicalize().unwrap().display().to_string();
    (folder, path)
}

#[test]
fn ca3_the_usual_agents_are_there_without_a_file() {
    let folder = tempdir().unwrap();
    let catalog = Catalog::load(&folder.path().join("config.toml"));
    assert_eq!(names(&catalog), ["Claude Code", "Codex", "Gemini"]);
    let commands: Vec<_> = catalog.agents.iter().flat_map(|agent| &agent.command).collect();
    assert_eq!(commands, ["claude", "codex", "gemini"]);
    assert!(catalog.warnings.is_empty());
}

#[test]
fn ca3_the_file_changes_one_and_adds_another() {
    let folder = tempdir().unwrap();
    let file = folder.path().join("config.toml");
    let text = r##"
[terminal]
background = "#101010"

[agents.claude]
command = ["claude", "--model", "opus"]

[agents.aider]
name = "Aider"
command = ["aider", "--no-auto-commits"]

[agents.other]
command = ["other"]
"##;
    std::fs::write(&file, text).unwrap();
    let catalog = Catalog::load(&file);
    assert_eq!(names(&catalog), ["Claude Code", "Codex", "Gemini", "Aider", "other"]);
    let claude = catalog.agent("claude").unwrap();
    let (args, session) = claude.new_session();
    let session = session.unwrap();
    assert_eq!(uuid::Uuid::parse_str(&session).unwrap().to_string(), session);
    assert_eq!(args, ["--model", "opus", "--session-id", &session]);
    let aider = catalog.agent("aider").unwrap();
    assert_eq!(aider.new_session(), (vec!["--no-auto-commits".to_owned()], None));
}

#[test]
fn ca4_an_agent_without_a_command_is_left_out_and_said() {
    for entry in ["", "command = \"aider\"", "command = []", "command = [\"aider\", 1]"] {
        let catalog = Catalog::parse(&format!("[agents.aider]\n{entry}\n[agents.mine]\ncommand = [\"mine\"]"));
        assert_eq!(names(&catalog), ["Claude Code", "Codex", "Gemini", "mine"], "{entry}");
        assert_eq!(
            catalog.warnings,
            ["Invalid agent \"aider\" in config.toml: command must be a non-empty list of strings"]
        );
    }
    // Also one of the usual ones.
    let catalog = Catalog::parse("[agents.codex]\ncommand = []");
    assert_eq!(names(&catalog), ["Claude Code", "Gemini"]);
    assert_eq!(catalog.warnings.len(), 1);
}

#[test]
fn ca4_a_file_that_is_not_toml_leaves_the_usual_ones() {
    let catalog = Catalog::parse("[terminal]\nfont-size = 12\n[agents.aider\n");
    assert_eq!(names(&catalog), ["Claude Code", "Codex", "Gemini"]);
    assert_eq!(
        catalog.warnings,
        ["Could not read the agents of config.toml: line 3 is not valid TOML"]
    );
    // An error at the start of its line.
    let catalog = Catalog::parse("[terminal]\nfont-size = 12\n= 1\n");
    assert_eq!(
        catalog.warnings,
        ["Could not read the agents of config.toml: line 3 is not valid TOML"]
    );
}

#[test]
fn ca4_a_file_that_cannot_be_read_is_said_and_one_that_is_not_there_is_not() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("config.toml");
    assert_eq!(Catalog::load(&file), Catalog::default());
    std::fs::write(&file, b"[agents.codex]\ncommand = [\"\xff\"]").unwrap();
    let catalog = Catalog::load(&file);
    assert_eq!(names(&catalog), ["Claude Code", "Codex", "Gemini"]);
    assert_eq!(catalog.warnings.len(), 1);
    assert!(catalog.warnings[0].starts_with("Could not read config.toml: "), "{:?}", catalog.warnings);
}

#[test]
fn ca8_a_session_of_the_user_is_kept_and_only_two_agents_resume() {
    for option in ["--session-id=1", "--resume", "-r", "--continue", "-c"] {
        let claude = agent("claude", &["claude", option]);
        assert_eq!(claude.new_session(), (vec![option.to_owned()], None));
    }
    let claude = agent("claude", &["claude", "--model", "opus"]);
    let id = "550e8400-e29b-41d4-a716-446655440000";
    assert_eq!(claude.resume(id), ["--model", "opus", "--resume", id]);
    assert_eq!(agent("codex", &["codex", "--search"]).resume(id), ["--search", "resume", id]);
    assert_eq!(agent("codex", &["codex"]).new_session(), (Vec::new(), None));
    assert!(!terminal_agents::resumes("gemini") && terminal_agents::resumes("codex"));
}

#[tokio::test]
async fn ca5_without_its_folder_or_its_program_there_is_no_thread() {
    let data = tempdir().unwrap();
    let core = Core::initialize(data.path().to_path_buf()).unwrap();
    let (_folder, path) = repository();
    let missing = dirs::home_dir().unwrap().join("dev/nope-hu4").display().to_string();
    let none = agent("codex", &["codex-hu4", "x"]);
    let error = core.start_terminal(&none, None, Some(path)).await.unwrap_err();
    assert_eq!(error.message, "Could not start Codex: \"codex-hu4\" was not found");
    let error = core.start_terminal(&none, None, Some(missing)).await.unwrap_err();
    assert_eq!(error.message, "The folder does not exist: ~/dev/nope-hu4");
    assert!(core.list_conversations(None).await.unwrap().is_empty());
}

#[tokio::test]
async fn ca1_a_thread_says_what_runs_and_keeps_how_it_ended() {
    let data = tempdir().unwrap();
    let core = Core::initialize(data.path().to_path_buf()).unwrap();
    let (_folder, path) = repository();
    let claude = TerminalAgent { name: "Claude Code".into(), ..agent("claude", &["sh", "agent.sh"]) };
    let (thread, launch) = core.start_terminal(&claude, None, Some(path.clone())).await.unwrap();
    assert_eq!(thread.title, "Claude Code");
    assert_eq!(thread.repository_path.as_deref(), Some(path.as_str()));
    assert!(launch.program.is_absolute() && launch.program.ends_with("sh"));
    assert_eq!(launch.folder.unwrap().display().to_string(), path);
    let first = launch.session.unwrap();
    assert_eq!(launch.args, ["agent.sh", "--session-id", &first]);

    let read = async || {
        // As the app starts again.
        let core = Core::initialize(data.path().to_path_buf()).unwrap();
        core.get_conversation(thread.id.clone()).await.unwrap()
    };
    let stored = read().await;
    assert_eq!(stored.terminal, thread.terminal);
    // It is not a chat of an agent.
    assert_eq!(stored.agent_id, None);
    let terminal = stored.terminal.unwrap();
    assert_eq!((terminal.agent.as_str(), terminal.end), ("claude", None));
    assert_eq!(terminal.session.as_ref(), Some(&first));
    for end in [TerminalEnd::Code(0), TerminalEnd::Code(1), TerminalEnd::Stopped] {
        core.end_terminal(thread.id.clone(), end).await.unwrap();
        assert_eq!(read().await.terminal.unwrap().end, Some(end));
    }

    // It goes on with its session, also after it was settled.
    let settled = Placement { settled_at: Some(std::time::SystemTime::now()), ..Placement::default() };
    core.place_conversation(thread.id.clone(), settled).await.unwrap();
    let (again, launch) = core.restart_terminal(&claude, thread.id.clone(), true).await.unwrap();
    assert_eq!(launch.args, ["agent.sh", "--resume", &first]);
    assert_eq!((again.settled_at, again.terminal.unwrap().end), (None, None));
    // Or in another one.
    let (again, launch) = core.restart_terminal(&claude, thread.id.clone(), false).await.unwrap();
    let second = launch.session.unwrap();
    assert_ne!(second, first);
    assert_eq!(again.terminal.unwrap().session, Some(second));
    core.delete_conversation(thread.id.clone()).await.unwrap();
}

#[tokio::test]
async fn ca5_a_restart_that_cannot_be_leaves_the_thread_as_it_was() {
    let data = tempdir().unwrap();
    let core = Core::initialize(data.path().to_path_buf()).unwrap();
    let (thread, _) = core.start_terminal(&agent("codex", &["sh"]), None, None).await.unwrap();
    core.end_terminal(thread.id.clone(), TerminalEnd::Code(1)).await.unwrap();
    let none = agent("codex", &["codex-hu4"]);
    let error = core.restart_terminal(&none, thread.id.clone(), false).await.unwrap_err();
    assert_eq!(error.message, "Could not start Codex: \"codex-hu4\" was not found");
    // Codex tells its session to nobody yet.
    assert!(core.restart_terminal(&agent("codex", &["sh"]), thread.id.clone(), true).await.is_err());
    let terminal = core.get_conversation(thread.id).await.unwrap().terminal.unwrap();
    assert_eq!(terminal.end, Some(TerminalEnd::Code(1)));

    let chat = core.create_conversation(None, "chat".into(), None).await.unwrap();
    assert_eq!(chat.terminal, None);
    assert!(core.end_terminal(chat.id, TerminalEnd::Stopped).await.is_err());
}

#[test]
fn ca2_the_row_says_only_what_the_terminal_does() {
    let now = std::time::SystemTime::now();
    let thread = |terminal| Activity {
        approval: false,
        question: false,
        unseen: None,
        running: None,
        last: now,
        pinned: None,
        settled: None,
        terminal: Some(terminal),
    };
    let expected = [
        (TerminalState::Running, State::Running, "Running", true),
        (TerminalState::Exited, State::Exited, "Exited", false),
        (TerminalState::Failed, State::Failed, "Failed", false),
    ];
    for (terminal, state, label, pending) in expected {
        let thread = thread(terminal);
        assert_eq!(thread.state(), state);
        assert_eq!(state.label(&thread, now), label);
        assert_eq!(thread.is_pending(), pending);
        assert_eq!(thread.section(), Section::Active);
    }
}
