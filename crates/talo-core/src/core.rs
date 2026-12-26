//! Application entry point for UIs.
//!
//! Replaces the original desktop shell's `setup()` and its persistence commands:
//! one [`Core`] owns the data directory, the SQLite [`Database`] and the [`AgentService`].

use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::agents::claude::ClaudeAdapter;
use crate::agents::opencode::{self, OpenCodeAdapter};
use crate::agents::{AgentAdapter, AgentModelChoice, PermissionLevel};
use crate::database::{Database, ProjectScript};
use crate::errors::{AppError, AppResult};
use crate::git;
use crate::github::{self, GitHubLink};
use crate::models::{
    Conversation, Message, MessageRole, MessageStatus, NewConversation, Placement, Project,
    ProjectFolder, TerminalEnd, TerminalThread,
};
use crate::services::agent::AgentService;
use crate::services::{chat_background, persistence};
use crate::terminal_agents::{self, Launch, TerminalAgent};
use crate::worktrees;

// Error kinds returned by Core itself. Values match the original desktop commands
// (`commands/persistence.rs`, `commands/chat_background.rs`), so UIs keep the same contract.
/// A blocking storage task failed to join.
const STORAGE_ERROR: &str = "storage";
/// The repository folder could not be resolved through git.
const GIT_ERROR: &str = "git";
/// The blocking chat-background copy task failed to join.
const BACKGROUND_STORAGE_ERROR: &str = "background_storage";

/// Talo backend handle. Cheap to clone; clones share the database and agent service.
#[derive(Clone)]
pub struct Core {
    data_dir: PathBuf,
    database: Database,
    agents: Arc<AgentService>,
}

impl Core {
    /// Opens (and migrates) the database in `data_dir` and starts the agent service. New
    /// conversations use Claude Code, or OpenCode with `AGENT_DECK_AGENT=opencode`; each one goes on
    /// with the agent it started with.
    pub fn initialize(data_dir: PathBuf) -> AppResult<Self> {
        let database = Database::initialize(&data_dir)?;
        let claude: Arc<dyn AgentAdapter> = Arc::new(ClaudeAdapter::new(data_dir.join("scratch")));
        let opencode: Arc<dyn AgentAdapter> = Arc::new(OpenCodeAdapter::new(data_dir.clone())?);
        let (default, other) = if std::env::var_os("AGENT_DECK_AGENT")
            .is_some_and(|agent| agent == opencode::PROVIDER)
        {
            (opencode, claude)
        } else {
            (claude, opencode)
        };
        let agents = Arc::new(AgentService::with_agents(
            database.clone(),
            default,
            vec![other],
        ));
        Ok(Self {
            data_dir,
            database,
            agents,
        })
    }

    pub fn data_dir(&self) -> &Path {
        &self.data_dir
    }

    pub fn database(&self) -> &Database {
        &self.database
    }

    /// Agent service (Claude Code, OpenCode): status, models, skills, files, sessions, send and cancel.
    ///
    /// Agent progress is delivered through the callback passed to
    /// [`AgentService::send_with_context`] and [`AgentService::cancel`]. Each call receives an
    /// [`AgentNotification`](crate::services::agent::AgentNotification) (conversation id,
    /// message id and event). The original desktop app forwarded these as `agent:update`
    /// window events; a UI now consumes them directly from the callback.
    pub fn agents(&self) -> &AgentService {
        &self.agents
    }

    // `Database` only holds the database file path, so each call clones that handle and moves it
    // onto a blocking thread, which opens its own SQLite connection off the Tokio workers.
    async fn run<T: Send + 'static>(
        &self,
        operation: impl FnOnce(Database) -> AppResult<T> + Send + 'static,
    ) -> AppResult<T> {
        let database = self.database.clone();
        tokio::task::spawn_blocking(move || operation(database))
            .await
            .map_err(|error| AppError::new(STORAGE_ERROR, error.to_string()))?
    }

    pub async fn create_project(
        &self,
        name: String,
        description: Option<String>,
    ) -> AppResult<Project> {
        self.run(move |db| persistence::create_project(&db, name, description))
            .await
    }

    pub async fn list_projects(&self) -> AppResult<Vec<Project>> {
        self.run(move |db| persistence::list_projects(&db)).await
    }

    pub async fn get_project(&self, project_id: String) -> AppResult<Project> {
        self.run(move |db| persistence::get_project(&db, project_id))
            .await
    }

    pub async fn update_project(
        &self,
        project_id: String,
        name: String,
        description: Option<String>,
    ) -> AppResult<Project> {
        self.run(move |db| persistence::update_project(&db, project_id, name, description))
            .await
    }

    /// Adds the repository that `folder` is in as a project, with its main checkout as the folder and
    /// that folder's name, or finds the one it already is. The threads without a project whose folder
    /// is one of the repository's checkouts are its own from then on. Fails with
    /// [`NOT_A_REPOSITORY`](worktrees::NOT_A_REPOSITORY) if there is none.
    pub async fn add_project(&self, folder: PathBuf) -> AppResult<ProjectFolder> {
        self.take_folder(None, folder).await
    }

    /// As [`Core::add_project`], for a project that has no folder yet, which keeps its name.
    pub async fn choose_project_folder(
        &self,
        project_id: String,
        folder: PathBuf,
    ) -> AppResult<ProjectFolder> {
        self.take_folder(Some(project_id), folder).await
    }

    async fn take_folder(
        &self,
        project_id: Option<String>,
        folder: PathBuf,
    ) -> AppResult<ProjectFolder> {
        let folders = checkouts(&folder).await?;
        self.run(move |db| persistence::take_folder(&db, project_id, &folders))
            .await
    }

    /// The project of the repository that `folder` is in, if it was added.
    pub async fn project_of(&self, folder: PathBuf) -> AppResult<Option<Project>> {
        let folders = checkouts(&folder).await?;
        self.run(move |db| db.project_in(&folders)).await
    }

    /// Takes a project out of the list. Its threads stay, without a project, and so does its folder.
    pub async fn delete_project(&self, project_id: String) -> AppResult<()> {
        self.run(move |db| persistence::delete_project(&db, project_id))
            .await
    }

    /// The commands that a project offers, in the order they were added.
    pub async fn project_scripts(&self, project_id: String) -> AppResult<Vec<ProjectScript>> {
        self.run(move |db| db.list_scripts(&project_id)).await
    }

    pub async fn add_project_script(
        &self,
        project_id: String,
        name: String,
        command: String,
    ) -> AppResult<()> {
        self.run(move |db| db.add_script(&project_id, &name, &command)).await
    }

    pub async fn change_project_script(
        &self,
        script_id: String,
        name: String,
        command: String,
    ) -> AppResult<()> {
        self.run(move |db| db.change_script(&script_id, &name, &command)).await
    }

    pub async fn delete_project_script(&self, script_id: String) -> AppResult<()> {
        self.run(move |db| db.delete_script(&script_id)).await
    }

    /// The threads of `folder` are on `branch` from now on.
    pub async fn move_to_branch(&self, folder: String, branch: String) -> AppResult<()> {
        self.run(move |db| db.move_to_branch(&folder, &branch)).await
    }

    /// Creates a conversation. With `repository_path`, the repository root and current branch
    /// (or short revision when detached) are resolved through git and stored with it.
    pub async fn create_conversation(
        &self,
        project_id: Option<String>,
        title: String,
        repository_path: Option<String>,
    ) -> AppResult<Conversation> {
        self.create(NewConversation {
            project_id,
            title,
            repository_path,
            ..NewConversation::default()
        })
        .await
    }

    /// As [`Core::create_conversation`], with everything a new one can have. Without a project, it is in
    /// the one of its repository, if there is one.
    pub async fn create(&self, mut new: NewConversation) -> AppResult<Conversation> {
        let repository = match new.repository_path.take() {
            Some(path) => Some(
                git::git_repository(path)
                    .await
                    .map_err(|message| AppError::new(GIT_ERROR, message))?,
            ),
            None => None,
        };
        if let (None, Some(repository)) = (&new.project_id, &repository) {
            // It is a thread all the same if git does not say.
            let project = self.project_of(PathBuf::from(&repository.path)).await;
            new.project_id = project.ok().flatten().map(|project| project.id);
        }
        self.run(move |db| {
            let branch = repository
                .as_ref()
                .map(|repo| repo.branch.clone().unwrap_or_else(|| repo.revision.clone()));
            new.repository_path = repository.map(|repo| repo.path);
            persistence::insert_conversation(&db, new, branch.as_deref())
        })
        .await
    }

    /// A thread whose agent runs in a terminal, titled as `agent`, and what to run in it. If its folder
    /// or its program is not there, no thread is created.
    pub async fn start_terminal(
        &self,
        agent: &TerminalAgent,
        project_id: Option<String>,
        folder: Option<String>,
    ) -> AppResult<(Conversation, Launch)> {
        let launch = agent.prepare(folder.as_deref(), None).await?;
        let new = NewConversation {
            project_id,
            title: agent.name.clone(),
            repository_path: folder,
            terminal: Some(TerminalThread {
                agent: agent.id.clone(),
                end: None,
                session: launch.session.clone(),
            }),
            ..NewConversation::default()
        };
        Ok((self.create(new).await?, launch))
    }

    /// Runs the agent of a terminal thread again: going on with its session if it `resumes`, or in a new
    /// one. If it cannot, the thread stays as it was.
    pub async fn restart_terminal(
        &self,
        agent: &TerminalAgent,
        conversation_id: String,
        resumes: bool,
    ) -> AppResult<(Conversation, Launch)> {
        let thread = self.get_conversation(conversation_id.clone()).await?;
        let session = thread.terminal.and_then(|terminal| terminal.session);
        let session = session.filter(|_| resumes && terminal_agents::resumes(&agent.id));
        if resumes && session.is_none() {
            return Err(AppError::new("not_found", "There is no session to resume"));
        }
        let launch = agent.prepare(thread.repository_path.as_deref(), session.as_deref()).await?;
        let session = launch.session.clone();
        let thread = self
            .run(move |db| db.begin_terminal(&conversation_id, session.as_deref()))
            .await?;
        Ok((thread, launch))
    }

    /// The agent of a terminal thread ended.
    pub async fn end_terminal(&self, conversation_id: String, end: TerminalEnd) -> AppResult<()> {
        self.run(move |db| db.end_terminal(&conversation_id, end)).await
    }

    /// A conversation beside `thread_id`: its first message starts from everything said in the thread,
    /// and nothing of it changes the thread. It is in no list, always asks before changing something,
    /// and is gone when it is ended ([`Core::end_side_conversation`]), its thread deleted or the app
    /// started again.
    pub async fn create_side_conversation(&self, thread_id: String) -> AppResult<Conversation> {
        self.run(move |db| persistence::create_side_conversation(&db, thread_id))
            .await
    }

    /// Stops what it does, if anything, and deletes it.
    pub async fn end_side_conversation(&self, conversation_id: String) -> AppResult<()> {
        let agents = self.agents.clone();
        tokio::spawn(async move { agents.end_side_conversation(conversation_id).await })
            .await
            .map_err(|error| AppError::new(STORAGE_ERROR, error.to_string()))?
    }

    /// Only the threads: not the conversations beside them.
    pub async fn list_conversations(
        &self,
        project_id: Option<String>,
    ) -> AppResult<Vec<Conversation>> {
        self.run(move |db| persistence::list_conversations(&db, project_id))
            .await
    }

    pub async fn get_conversation(&self, conversation_id: String) -> AppResult<Conversation> {
        self.run(move |db| persistence::get_conversation(&db, conversation_id))
            .await
    }

    /// Changes the title of a thread, trimmed; also while its agent works. It does not count as
    /// activity.
    pub async fn rename_conversation(
        &self,
        conversation_id: String,
        title: String,
    ) -> AppResult<Conversation> {
        self.run(move |db| persistence::rename_conversation(&db, conversation_id, title))
            .await
    }

    /// The model and effort of the thread's messages from now on (`None`: the agent's own); one on its
    /// way keeps its own, since each is sent with its model
    /// ([`AgentService::send_with_context`]). It does not count as activity.
    pub async fn choose_model(
        &self,
        conversation_id: String,
        model: Option<AgentModelChoice>,
    ) -> AppResult<()> {
        self.run(move |db| persistence::choose_model(&db, conversation_id, model))
            .await
    }

    /// What the thread's agent may do without asking from its next message on; a run goes on with the
    /// level it started with. It does not count as activity.
    pub async fn choose_permission(
        &self,
        conversation_id: String,
        level: PermissionLevel,
    ) -> AppResult<()> {
        self.run(move |db| persistence::choose_permission(&db, conversation_id, level))
            .await
    }

    /// Its last result was seen: [`Conversation::unseen`] is `None` until the next one. It does not
    /// count as activity.
    pub async fn mark_seen(&self, conversation_id: String) -> AppResult<()> {
        self.run(move |db| persistence::mark_seen(&db, conversation_id))
            .await
    }

    /// Pins or settles a thread, or puts it back. It does not count as activity. Sending a message
    /// puts a settled one back by itself.
    pub async fn place_conversation(
        &self,
        conversation_id: String,
        placement: Placement,
    ) -> AppResult<()> {
        self.run(move |db| persistence::place_conversation(&db, conversation_id, placement))
            .await
    }

    /// Deletes a thread and its messages, for good; the agent's own session stays. Fails with `busy`
    /// while its agent works or waits for an answer.
    pub async fn delete_conversation(&self, conversation_id: String) -> AppResult<()> {
        let agents = self.agents.clone();
        // On its own task, so it is never left halfway with a run able to begin.
        tokio::spawn(async move { agents.delete_conversation(conversation_id).await })
            .await
            .map_err(|error| AppError::new(STORAGE_ERROR, error.to_string()))?
    }

    /// The issues and pull requests linked to a thread, in the order they were added.
    pub async fn links(&self, conversation_id: String) -> AppResult<Vec<GitHubLink>> {
        self.run(move |db| db.links(&conversation_id)).await
    }

    /// Links what `text` says, a link or a short one, to a thread; `#12` is of the repository of
    /// `folder`. Fails with `validation` if it is none, and with `duplicate` if it is there.
    pub async fn add_link(
        &self,
        conversation_id: String,
        text: String,
        folder: Option<String>,
    ) -> AppResult<GitHubLink> {
        let repository = match folder.filter(|_| text.trim_start().starts_with('#')) {
            Some(folder) => github::repository_of(folder).await,
            None => None,
        };
        let link = GitHubLink::parse(&text, repository.as_deref())?;
        self.run(move |db| db.add_link(&conversation_id, &link).map(|()| link)).await
    }

    pub async fn remove_link(&self, conversation_id: String, link: GitHubLink) -> AppResult<()> {
        self.run(move |db| db.remove_link(&conversation_id, &link)).await
    }

    pub async fn create_message(
        &self,
        conversation_id: String,
        role: MessageRole,
        content: String,
        status: MessageStatus,
    ) -> AppResult<Message> {
        self.run(move |db| persistence::create_message(&db, conversation_id, role, content, status))
            .await
    }

    pub async fn list_messages(&self, conversation_id: String) -> AppResult<Vec<Message>> {
        self.run(move |db| persistence::list_messages(&db, conversation_id))
            .await
    }

    pub async fn update_message(
        &self,
        message_id: String,
        content: String,
        status: MessageStatus,
    ) -> AppResult<Message> {
        self.run(move |db| persistence::update_message(&db, message_id, content, status))
            .await
    }

    pub async fn recover_interrupted_message(
        &self,
        message_id: String,
        content: String,
    ) -> AppResult<Message> {
        self.run(move |db| persistence::recover_interrupted_message(&db, message_id, content))
            .await
    }

    /// Copies a background image into `data_dir/backgrounds` and returns the stored path.
    pub async fn save_chat_background(&self, source: PathBuf) -> AppResult<String> {
        let data_dir = self.data_dir.clone();
        tokio::task::spawn_blocking(move || chat_background::save(&data_dir, &source))
            .await
            .map_err(|error| AppError::new(BACKGROUND_STORAGE_ERROR, error.to_string()))?
    }
}

/// The folders of the repository that `folder` is in, the main one first.
async fn checkouts(folder: &Path) -> AppResult<Vec<PathBuf>> {
    let worktrees = worktrees::worktrees(folder).await?;
    Ok(worktrees.into_iter().map(|worktree| worktree.path).collect())
}
