//! Command line agents that run in a terminal as a thread (HU #4): which ones there are, from the
//! `[agents]` of `config.toml`, and what runs for each one. The terminal itself is the UI's; this is
//! apart from [`AgentAdapter`](crate::agents::AgentAdapter), which is for chats.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use toml_edit::{DocumentMut, Item};
use uuid::Uuid;

use crate::errors::{AppError, AppResult};
use crate::search_path;

pub const CLAUDE: &str = "claude";
pub const CODEX: &str = "codex";
pub const GEMINI: &str = "gemini";

/// Variables of the session this app may have been started from: an agent is not part of it.
pub use crate::agents::claude::INHERITED_ENV;

/// The provider of their sessions in `external_sessions`.
pub(crate) const PROVIDER: &str = "terminal";

/// With any of these the user chose the session, so Claude Code is given none.
const SESSION_OPTIONS: [&str; 5] = ["--session-id", "--resume", "-r", "--continue", "-c"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TerminalAgent {
    pub id: String,
    pub name: String,
    /// The program and its arguments; no shell reads them.
    pub command: Vec<String>,
}

/// The agents that can be chosen, the usual ones first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Catalog {
    pub agents: Vec<TerminalAgent>,
    /// Why some of `config.toml` are not there.
    pub warnings: Vec<String>,
}

impl Default for Catalog {
    fn default() -> Self {
        let usual = [(CLAUDE, "Claude Code"), (CODEX, "Codex"), (GEMINI, "Gemini")];
        let agents = usual.map(|(id, name)| TerminalAgent {
            id: id.to_owned(),
            name: name.to_owned(),
            command: vec![id.to_owned()],
        });
        Self { agents: agents.into(), warnings: Vec::new() }
    }
}

/// `~/.config/agent-deck/config.toml`
pub fn config_file() -> Option<PathBuf> {
    dirs::home_dir().map(|home| home.join(".config/agent-deck/config.toml"))
}

impl Catalog {
    /// The agents of `file`; without it, the usual ones. Blocking, but it is a small file.
    pub fn load(file: &Path) -> Self {
        match std::fs::read_to_string(file) {
            Ok(text) => Self::parse(&text),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Self::default(),
            Err(error) => {
                Self { warnings: vec![format!("Could not read config.toml: {error}")], ..Self::default() }
            }
        }
    }

    pub fn parse(text: &str) -> Self {
        let mut catalog = Self::default();
        let document = match text.parse::<DocumentMut>() {
            Ok(document) => document,
            Err(error) => {
                let line = error.span().map_or(1, |span| text[..span.start].matches('\n').count() + 1);
                let why = format!("Could not read the agents of config.toml: line {line} is not valid TOML");
                catalog.warnings.push(why);
                return catalog;
            }
        };
        let Some(entries) = document.get("agents").and_then(Item::as_table_like) else {
            return catalog;
        };
        for (id, entry) in entries.iter() {
            let place = catalog.agents.iter().position(|agent| agent.id == id);
            let Some(command) = command_of(entry) else {
                catalog.warnings.push(format!(
                    "Invalid agent \"{id}\" in config.toml: command must be a non-empty list of strings"
                ));
                if let Some(place) = place {
                    catalog.agents.remove(place);
                }
                continue;
            };
            let name = entry.get("name").and_then(Item::as_str).map(str::trim);
            let name = name.filter(|name| !name.is_empty()).map(str::to_owned);
            match place {
                Some(place) => {
                    let agent = &mut catalog.agents[place];
                    agent.command = command;
                    agent.name = name.unwrap_or(std::mem::take(&mut agent.name));
                }
                None => catalog.agents.push(TerminalAgent {
                    id: id.to_owned(),
                    name: name.unwrap_or_else(|| id.to_owned()),
                    command,
                }),
            }
        }
        catalog
    }

    pub fn agent(&self, id: &str) -> Option<&TerminalAgent> {
        self.agents.iter().find(|agent| agent.id == id)
    }
}

fn command_of(entry: &Item) -> Option<Vec<String>> {
    let command = entry.get("command")?.as_array()?;
    let words: Option<Vec<_>> = command.iter().map(|word| Some(word.as_str()?.to_owned())).collect();
    words.filter(|words| !words.is_empty())
}

/// What to run for a thread.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Launch {
    pub program: PathBuf,
    pub args: Vec<String>,
    /// `None`: the user's folder.
    pub folder: Option<PathBuf>,
    /// Its `PATH`: that of the user's shell.
    pub path: OsString,
    /// The session it can be resumed with later.
    pub session: Option<String>,
}

/// Whether a session of `agent` can be gone on with.
pub fn resumes(agent: &str) -> bool {
    matches!(agent, CLAUDE | CODEX)
}

impl TerminalAgent {
    /// The arguments of a new session, and its id if the agent takes one from here.
    pub fn new_session(&self) -> (Vec<String>, Option<String>) {
        let mut args = self.command[1..].to_vec();
        let chosen = |arg: &String| SESSION_OPTIONS.contains(&arg.split('=').next().unwrap_or(arg));
        if self.id != CLAUDE || args.iter().any(chosen) {
            return (args, None);
        }
        let session = Uuid::new_v4().to_string();
        args.extend(["--session-id".to_owned(), session.clone()]);
        (args, Some(session))
    }

    /// The arguments that go on with `session`.
    pub fn resume(&self, session: &str) -> Vec<String> {
        let mut args = self.command[1..].to_vec();
        let resume = if self.id == CODEX { "resume" } else { "--resume" };
        args.extend([resume.to_owned(), session.to_owned()]);
        args
    }

    /// What to run in `folder`, going on with `session` or as a new one. Fails with what the user is
    /// told if the folder or the program is not there.
    pub async fn prepare(&self, folder: Option<&str>, session: Option<&str>) -> AppResult<Launch> {
        let fail = |why| Err(AppError::new("terminal_agent", why));
        if let Some(folder) = folder.filter(|folder| !Path::new(folder).is_dir()) {
            return fail(format!("The folder does not exist: {}", under_home(folder)));
        }
        let folder = folder.map(PathBuf::from);
        let program = &self.command[0];
        let (file, path) = search_path::locate(program, folder.as_deref()).await;
        let Some(file) = file else {
            return fail(format!("Could not start {}: \"{program}\" was not found", self.name));
        };
        let (args, session) = match session {
            Some(session) => (self.resume(session), Some(session.to_owned())),
            None => self.new_session(),
        };
        Ok(Launch { program: file, args, folder, path, session })
    }
}

/// `folder` with `~` for the user's folder.
fn under_home(folder: &str) -> String {
    let home = dirs::home_dir().unwrap_or_default();
    match Path::new(folder).strip_prefix(&home) {
        Ok(rest) if !home.as_os_str().is_empty() => Path::new("~").join(rest).display().to_string(),
        _ => folder.to_owned(),
    }
}
