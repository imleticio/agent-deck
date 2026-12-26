//! Claude Code, through the user's own `claude` command and its login.
//!
//! Each message runs `claude --print` once with `stream-json` on both sides, in the chat's
//! folder, and resumes the chat's session. The process stays open while the turn runs, so it can
//! be asked for permission and be interrupted.

mod models;
mod permissions;
mod processes;
mod protocol;

use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use async_trait::async_trait;
use serde_json::Value;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::{ChildStderr, ChildStdin, Command};
use tokio::sync::{mpsc, oneshot, watch};
use tokio::task::AbortHandle;
use tokio::time::{Instant, timeout};

use crate::agents::{
    AgentAdapter, AgentEvent, AgentInfo, AgentModel, AgentModelChoice, AgentSkill, AgentTask,
    AgentUpdate, Answer, EventStream, PermissionLevel, PromptAttachments,
};
use crate::errors::{AppError, AppResult};
use crate::services::images::Image;
use crate::search_path;
use processes::Tree;
use protocol::{Output, Translator};

/// The agent as stored with each conversation.
pub const PROVIDER: &str = "claude";

/// How long `claude --version` and `claude auth status` may take.
const CHECK_TIMEOUT: Duration = Duration::from_secs(10);

/// How long the process may take to end once its turn did, or after an interrupt.
const EXIT_TIMEOUT: Duration = Duration::from_secs(3);

/// How much of the end of stderr is kept to explain a crash.
const MAX_STDERR: usize = 2_000;

/// Tools that need a screen this app does not have yet.
const DISALLOWED_TOOLS: &str = "EnterPlanMode,ExitPlanMode";

/// Changing a file is always asked in a side conversation, also with a rule of the user's that allows it:
/// Claude Code looks at these first.
const SIDE_SETTINGS: &str =
    r#"{"permissions":{"ask":["Edit","MultiEdit","Write","NotebookEdit"]}}"#;

const NOTHING_TO_FORK: &str =
    "Claude has nothing of this thread to go on from yet. Try again once it replies there";

/// Set when this app itself was started from a Claude Code session; the child is not part of it.
pub const INHERITED_ENV: [&str; 6] = [
    "CLAUDECODE",
    "CLAUDE_CODE_ENTRYPOINT",
    "CLAUDE_CODE_SESSION_ID",
    "CLAUDE_CODE_CHILD_SESSION",
    // With it, every thread would share that session's task list.
    "CLAUDE_CODE_TASK_LIST_ID",
    "CLAUDE_PROJECT_DIR",
];

pub struct ClaudeAdapter {
    program: OsString,
    /// Where chats without a repository run.
    scratch: PathBuf,
    shared: Arc<Shared>,
    /// What Claude Code said, once it did. Held while it is asked, so it is asked once.
    models: tokio::sync::Mutex<Option<Vec<AgentModel>>>,
}

#[derive(Default)]
struct Shared {
    subscribers: Mutex<Vec<mpsc::UnboundedSender<AppResult<AgentUpdate>>>>,
    /// The process of each session, until it ends.
    runs: Mutex<HashMap<String, Run>>,
    /// Sessions given an id but not started yet, so there is nothing to resume.
    fresh: Mutex<HashSet<String>>,
    /// The session that each fork is a copy of.
    forks: Mutex<HashMap<String, String>>,
    /// The tasks of each session: Claude Code keeps them from one message to the next, and only
    /// tells what changes.
    tasks: Mutex<HashMap<String, Vec<AgentTask>>>,
}

#[derive(Clone)]
struct Run {
    input: mpsc::UnboundedSender<Input>,
    ended: watch::Receiver<bool>,
    /// Its process now; 0 while there is none.
    pid: Arc<AtomicU32>,
    /// What it started.
    tree: Tree,
    /// What drives it; its process is killed with it.
    task: AbortHandle,
}

enum Input {
    Answer {
        id: String,
        answer: Answer,
        /// Told once the answer reached Claude, or why it cannot; dropped if it was not waiting
        /// for it.
        taken: oneshot::Sender<AppResult<()>>,
    },
    Interrupt,
}

/// How a process ended.
enum Ending {
    Finished,
    SessionNotFound,
}

/// What a process does with the session of its turn.
enum Start {
    New,
    Resume,
    /// It is new, with what was said in this one.
    Fork(String),
}

struct Turn {
    program: OsString,
    session: String,
    /// Every update of a turn belongs to one reply.
    reply: String,
    content: String,
    images: Vec<Image>,
    model: Option<AgentModelChoice>,
    permission: PermissionLevel,
    side: bool,
    directory: PathBuf,
    pid: Arc<AtomicU32>,
    tree: Tree,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl ClaudeAdapter {
    /// Runs `claude` from PATH; chats without a repository run in `scratch`.
    pub fn new(scratch: PathBuf) -> Self {
        Self::with_program(scratch, "claude".into())
    }

    /// Another `claude` program, for tests.
    pub fn with_program(scratch: PathBuf, program: OsString) -> Self {
        Self {
            program,
            scratch,
            shared: Arc::default(),
            models: tokio::sync::Mutex::default(),
        }
    }

    /// The output of a short `claude` command; `None` if it could not run or took too long.
    async fn check(&self, args: &[&str]) -> Option<std::process::Output> {
        let output = command(&self.program)
            .await
            .args(args)
            .stdin(Stdio::null())
            .kill_on_drop(true)
            .output();
        timeout(CHECK_TIMEOUT, output).await.ok()?.ok()
    }

    async fn version(&self) -> Option<String> {
        let output = self.check(&["--version"]).await?;
        let version = String::from_utf8(output.stdout).ok()?.trim().to_owned();
        (output.status.success() && !version.is_empty()).then_some(version)
    }

    /// Whether `claude auth status` says there is no login. Anything unclear counts as signed in:
    /// the turn itself then shows Claude's own error.
    async fn signed_out(&self) -> bool {
        self.check(&["auth", "status"])
            .await
            .and_then(|output| serde_json::from_slice::<Value>(&output.stdout).ok())
            .is_some_and(|status| status["loggedIn"] == false)
    }

    /// The folder of the threads without a repository.
    async fn scratch(&self) -> AppResult<PathBuf> {
        tokio::fs::create_dir_all(&self.scratch)
            .await
            .map_err(|_| AppError::new("storage", "Could not create the thread's folder"))?;
        Ok(self.scratch.clone())
    }

    fn run(&self, session: &str) -> Option<Run> {
        lock(&self.shared.runs).get(session).cloned()
    }
}

async fn command(program: &OsString) -> Command {
    let mut command = search_path::command(program).await;
    for name in INHERITED_ENV {
        command.env_remove(name);
    }
    command
}

#[async_trait]
impl AgentAdapter for ClaudeAdapter {
    fn provider(&self) -> &'static str {
        PROVIDER
    }

    fn name(&self) -> &'static str {
        "Claude"
    }

    fn picks_models(&self) -> bool {
        true
    }

    fn takes_images(&self) -> bool {
        true
    }

    fn permission_levels(&self) -> &'static [PermissionLevel] {
        &PermissionLevel::ALL
    }

    async fn info(&self) -> AppResult<AgentInfo> {
        let version = self.version().await;
        let problem = if version.is_none() {
            Some("Claude Code is not installed, or `claude` is not on PATH")
        } else if self.signed_out().await {
            Some("you are not signed in. Run `claude auth login` in a terminal")
        } else {
            None
        };
        Ok(AgentInfo {
            name: self.name(),
            installed: version.is_some(),
            available: problem.is_none(),
            version,
            endpoint: None,
            problem: problem.map(str::to_owned),
        })
    }

    async fn ensure_available(&self) -> AppResult<()> {
        if self.version().await.is_none() {
            return Err(AppError::new(
                "not_installed",
                "Claude Code is not installed, or `claude` is not on PATH",
            ));
        }
        Ok(())
    }

    async fn models(&self) -> AppResult<Vec<AgentModel>> {
        let mut models = self.models.lock().await;
        if let Some(models) = &*models {
            return Ok(models.clone());
        }
        let list = models::ask(&self.program, &self.scratch().await?).await?;
        Ok(models.insert(list).clone())
    }

    async fn skills(&self, _directory: Option<&str>) -> AppResult<Vec<AgentSkill>> {
        Ok(Vec::new())
    }

    async fn files(&self, _directory: &str, _query: &str) -> AppResult<Vec<String>> {
        Ok(Vec::new())
    }

    /// Only picks the id: Claude Code creates the session with the first message.
    async fn create_session(&self, _title: &str) -> AppResult<String> {
        let id = uuid::Uuid::new_v4().to_string();
        lock(&self.shared.fresh).insert(id.clone());
        Ok(id)
    }

    fn forks(&self) -> bool {
        true
    }

    /// Only picks the id, too: the copy is made with the first message.
    async fn fork_session(&self, id: &str) -> AppResult<String> {
        if lock(&self.shared.fresh).contains(id) {
            return Err(AppError::new("not_found", NOTHING_TO_FORK));
        }
        let fork = self.create_session("").await?;
        lock(&self.shared.forks).insert(fork.clone(), id.to_owned());
        Ok(fork)
    }

    async fn get_session(&self, id: &str) -> AppResult<String> {
        Ok(id.to_owned())
    }

    async fn send_message(
        &self,
        session: &str,
        content: &str,
        model: Option<&AgentModelChoice>,
    ) -> AppResult<()> {
        self.send_with_attachments(session, content, model, &PromptAttachments::default())
            .await
    }

    async fn send_with_attachments(
        &self,
        session: &str,
        content: &str,
        model: Option<&AgentModelChoice>,
        attachments: &PromptAttachments,
    ) -> AppResult<()> {
        if !attachments.files.is_empty() {
            return Err(AppError::new(
                "validation",
                "File references are not available with Claude yet.",
            ));
        }
        // The last process may still be closing; two on one session would lose messages.
        if let Some(mut last) = self.run(session) {
            let _ = last.ended.wait_for(|ended| *ended).await;
        }
        let directory = match &attachments.directory {
            Some(directory) => PathBuf::from(directory),
            None => self.scratch().await?,
        };
        let (input, inputs) = mpsc::unbounded_channel();
        let (end, ended) = watch::channel(false);
        let pid = Arc::new(AtomicU32::new(0));
        let tree = Tree::default();
        let turn = Turn {
            program: self.program.clone(),
            session: session.to_owned(),
            reply: uuid::Uuid::new_v4().to_string(),
            content: content.to_owned(),
            images: attachments.images.clone(),
            model: model.cloned(),
            permission: attachments.permission,
            side: attachments.side,
            directory,
            pid: pid.clone(),
            tree: tree.clone(),
        };
        let shared = self.shared.clone();
        // Locked, so the run is there before it can end.
        let mut runs = lock(&self.shared.runs);
        let task = tokio::spawn(async move {
            turn.drive(&shared, inputs).await;
            lock(&shared.runs).remove(&turn.session);
            let _ = end.send(true);
        })
        .abort_handle();
        let run = Run {
            input,
            ended,
            pid,
            tree,
            task,
        };
        runs.insert(session.to_owned(), run);
        Ok(())
    }

    async fn respond(&self, session: &str, request: &str, answer: Answer) -> AppResult<()> {
        let not_waiting = || AppError::new("not_found", "Claude is not waiting any more");
        let (taken, answered) = oneshot::channel();
        let answer = Input::Answer {
            id: request.to_owned(),
            answer,
            taken,
        };
        self.run(session)
            .and_then(|run| run.input.send(answer).ok())
            .ok_or_else(not_waiting)?;
        answered.await.map_err(|_| not_waiting())?
    }

    /// Interrupts the turn and waits for its process to end, so the session keeps what was said.
    async fn cancel(&self, session: &str) -> AppResult<()> {
        if let Some(mut run) = self.run(session) {
            let _ = run.input.send(Input::Interrupt);
            let _ = run.ended.wait_for(|ended| *ended).await;
        }
        Ok(())
    }

    async fn kill(&self, session: &str) -> AppResult<()> {
        let Some(run) = self.run(session) else {
            return Ok(());
        };
        let pid = run.pid.load(Ordering::SeqCst);
        run.tree.grow((pid != 0).then_some(pid)).await;
        // Its number is free once it ended.
        run.pid.store(0, Ordering::SeqCst);
        run.task.abort();
        run.tree.kill().await;
        // Not before: until here, another call finds what is left.
        let mut runs = lock(&self.shared.runs);
        if runs
            .get(session)
            .is_some_and(|last| Arc::ptr_eq(&last.pid, &run.pid))
        {
            runs.remove(session);
        }
        Ok(())
    }

    async fn events(&self) -> AppResult<EventStream> {
        let (sender, mut updates) = mpsc::unbounded_channel();
        lock(&self.shared.subscribers).push(sender);
        Ok(Box::pin(async_stream::stream! {
            while let Some(update) = updates.recv().await {
                yield update;
            }
        }))
    }

    async fn shutdown(&self) -> AppResult<()> {
        let sessions: Vec<String> = lock(&self.shared.runs).keys().cloned().collect();
        futures_util::future::join_all(sessions.iter().map(|session| self.cancel(session))).await;
        Ok(())
    }
}

impl Shared {
    fn emit(&self, turn: &Turn, part: Option<String>, event: AgentEvent, model: Option<String>) {
        lock(&self.subscribers).retain(|subscriber| {
            subscriber
                .send(Ok(AgentUpdate {
                    session_id: turn.session.clone(),
                    message_id: Some(turn.reply.clone()),
                    part_id: part.clone(),
                    snapshot: false,
                    response_model: model.clone().map(|model| (PROVIDER.to_owned(), model)),
                    event: event.clone(),
                }))
                .is_ok()
        });
    }
}

impl Turn {
    /// Runs the turn to its end, which is always reported: completed or with an error.
    async fn drive(&self, shared: &Shared, mut inputs: mpsc::UnboundedReceiver<Input>) {
        let event = |event| shared.emit(self, None, event, None);
        // Before the process says anything, so what comes first is not dropped.
        event(AgentEvent::Started);
        let resume = !lock(&shared.fresh).contains(&self.session);
        let parent = lock(&shared.forks).get(&self.session).cloned();
        let forks = parent.is_some();
        let new = parent.map_or(Start::New, Start::Fork);
        let mut ending = if resume {
            self.process(shared, &mut inputs, &Start::Resume).await
        } else {
            self.process(shared, &mut inputs, &new).await
        };
        if resume && matches!(ending, Ok(Ending::SessionNotFound)) {
            event(AgentEvent::Status {
                text: "Claude no longer has this thread's session. A new one starts, without the \
                       earlier messages."
                    .into(),
            });
            ending = self.process(shared, &mut inputs, &new).await;
        }
        match ending {
            Ok(Ending::Finished) => {}
            Ok(Ending::SessionNotFound) if forks => event(AgentEvent::Error {
                message: NOTHING_TO_FORK.into(),
            }),
            Ok(Ending::SessionNotFound) => event(AgentEvent::Error {
                message: "Claude could not start the session".into(),
            }),
            Err(message) => event(AgentEvent::Error { message }),
        }
    }

    async fn command(&self, start: &Start) -> Command {
        let mut command = command(&self.program).await;
        command
            .args(["--print", "--verbose", "--include-partial-messages"])
            .args(["--input-format", "stream-json"])
            .args(["--output-format", "stream-json"])
            .args(["--permission-prompt-tool", "stdio"])
            // Whatever the user's default is: this app decides what does not need asking.
            .args(["--permission-mode", "default"])
            .args(["--disallowedTools", DISALLOWED_TOOLS]);
        match start {
            Start::New => command.args(["--session-id", &self.session]),
            Start::Resume => command.args(["--resume", &self.session]),
            // The copy has the id given here, not one of its own.
            Start::Fork(parent) => command.args([
                "--resume",
                parent,
                "--fork-session",
                "--session-id",
                &self.session,
            ]),
        };
        if self.side {
            command.args(["--settings", SIDE_SETTINGS]);
        }
        if let Some(model) = &self.model {
            command.args(["--model", &model.model_id]);
            if let Some(effort) = &model.variant {
                command.args(["--effort", effort]);
            }
        }
        command
            // The process ends with the turn, so nothing can be left running behind it.
            .env("CLAUDE_CODE_DISABLE_BACKGROUND_TASKS", "1")
            .current_dir(&self.directory)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        command
    }

    async fn process(
        &self,
        shared: &Shared,
        inputs: &mut mpsc::UnboundedReceiver<Input>,
        start: &Start,
    ) -> Result<Ending, String> {
        let mut child = self
            .command(start)
            .await
            .spawn()
            .map_err(|error| format!("Could not start Claude Code: {error}"))?;
        let (Some(mut stdin), Some(stdout), Some(stderr)) =
            (child.stdin.take(), child.stdout.take(), child.stderr.take())
        else {
            return Err("Could not talk to Claude Code".into());
        };
        self.pid.store(child.id().unwrap_or(0), Ordering::SeqCst);
        let tree = &self.tree;
        let stderr = tokio::spawn(tail(stderr));
        let mut lines = BufReader::new(stdout).lines();
        let tasks = lock(&shared.tasks).get(&self.session).cloned();
        let mut translator = Translator::new(tasks.unwrap_or_default());
        // Requests waiting for the user, whole: what is approved is what was shown.
        let mut waiting: HashMap<String, Value> = HashMap::new();
        // Whether the user told Claude Code to always ask about something; so until it says.
        let mut ask_rules = true;
        let mut deadline: Option<Instant> = None;
        let mut ending = None;

        // A process that is already gone is noticed below, when its output ends.
        write(&mut stdin, &protocol::initialize()).await;
        if self.permission == PermissionLevel::FullAccess {
            write(&mut stdin, &protocol::settings()).await;
        }
        write(&mut stdin, &protocol::user(&self.content, &self.images)).await;
        while ending.is_none() {
            let line = tokio::select! {
                line = lines.next_line() => match line {
                    Ok(Some(line)) => line,
                    Ok(None) | Err(_) => break,
                },
                Some(input) = inputs.recv() => {
                    match input {
                        Input::Interrupt => {
                            // Before it ends: a command may not end with it.
                            tree.grow(child.id()).await;
                            // The turn is over for the user: nothing can be approved in it.
                            waiting.clear();
                            write(&mut stdin, &protocol::interrupt()).await;
                            deadline = Some(Instant::now() + EXIT_TIMEOUT);
                        }
                        Input::Answer { id, answer, taken } => {
                            let Some(request) = waiting.get(&id) else {
                                continue;
                            };
                            let message = match protocol::answer(&id, request, &answer) {
                                Ok(message) => message,
                                // It still waits.
                                Err(error) => {
                                    let _ = taken.send(Err(error));
                                    continue;
                                }
                            };
                            let request = waiting.remove(&id).unwrap_or_default();
                            // The process is gone: the request ends with the turn.
                            if !write(&mut stdin, &message).await {
                                continue;
                            }
                            let _ = taken.send(Ok(()));
                            for event in translator.answered(&id, &request, &answer) {
                                shared.emit(self, None, event, None);
                            }
                            shared.emit(self, None, AgentEvent::AttentionResolved { id }, None);
                        }
                    }
                    continue;
                }
                () = sleep_until(deadline) => break,
            };
            for output in translator.line(&line) {
                match output {
                    Output::Started { model } => {
                        lock(&shared.fresh).remove(&self.session);
                        shared.emit(self, None, AgentEvent::Started, model);
                    }
                    Output::Event { part, event } => {
                        if let AgentEvent::Tasks { tasks } = &*event {
                            lock(&shared.tasks).insert(self.session.clone(), tasks.clone());
                        }
                        shared.emit(self, part, *event, None);
                    }
                    Output::Request { id, request } => {
                        if request["subtype"] != "can_use_tool" {
                            write(&mut stdin, &protocol::unsupported(&id)).await;
                        } else if deadline.is_some() {
                            // Being stopped: nothing begins, and nobody would answer it.
                        } else if permissions::allows(
                            self.permission,
                            &request,
                            &self.directory,
                            ask_rules,
                        ) {
                            write(&mut stdin, &protocol::allow(&id, &request["input"])).await;
                        } else if let Some(event) = translator.request(&id, &request) {
                            waiting.insert(id, request);
                            shared.emit(self, None, event, None);
                        } else {
                            let answer = protocol::deny(&id, "The question could not be shown.");
                            write(&mut stdin, &answer).await;
                        }
                    }
                    Output::RequestCancelled { id } => {
                        waiting.remove(&id);
                        shared.emit(
                            self,
                            None,
                            AgentEvent::AttentionResolved { id },
                            None,
                        );
                    }
                    Output::Settings { ask_rules: some } => ask_rules = some,
                    Output::SessionNotFound => ending = Some(Ok(Ending::SessionNotFound)),
                    Output::Finished(Ok(())) => {
                        shared.emit(self, None, AgentEvent::Completed, None);
                        ending = Some(Ok(Ending::Finished));
                    }
                    Output::Finished(Err(message)) => ending = Some(Err(message)),
                }
            }
        }
        // It did not listen to the interrupt: do not wait again.
        if deadline.is_some_and(|deadline| Instant::now() >= deadline) {
            tree.grow(child.id()).await;
            let _ = child.start_kill();
            tree.kill().await;
        }
        // Closing its input lets it save the session and leave.
        drop(stdin);
        // Read on, or a full pipe would keep it from ending; a command it left may keep the pipe
        // open after it.
        let drain = async {
            while let Ok(Some(_)) = lines.next_line().await {}
            std::future::pending::<()>().await
        };
        let status = timeout(EXIT_TIMEOUT, async {
            tokio::select! {
                status = child.wait() => status,
                () = drain => unreachable!("it never ends"),
            }
        })
        .await;
        if status.is_err() {
            let _ = child.kill().await;
        }
        self.pid.store(0, Ordering::SeqCst);
        if deadline.is_some() {
            tree.kill().await;
        }
        match (ending, status) {
            (Some(ending), _) => ending,
            (None, _) if deadline.is_some() => Err("Claude was stopped".into()),
            (None, status) => {
                let status = match status {
                    Ok(Ok(status)) => format!(" ({status})"),
                    _ => String::new(),
                };
                // Given up on if something it started keeps stderr open.
                let reason = timeout(EXIT_TIMEOUT, stderr).await;
                Err(match reason {
                    Ok(Ok(reason)) if !reason.is_empty() => {
                        format!("Claude Code ended early{status}: {reason}")
                    }
                    _ => format!("Claude Code ended early{status}"),
                })
            }
        }
    }
}

/// Whether it could be written.
async fn write(stdin: &mut ChildStdin, message: &Value) -> bool {
    let mut line = message.to_string();
    line.push('\n');
    stdin.write_all(line.as_bytes()).await.is_ok() && stdin.flush().await.is_ok()
}

async fn sleep_until(deadline: Option<Instant>) {
    match deadline {
        Some(deadline) => tokio::time::sleep_until(deadline).await,
        None => std::future::pending().await,
    }
}

/// Reads stderr to its end and gives its last part.
async fn tail(mut stderr: ChildStderr) -> String {
    let mut kept = Vec::new();
    let mut buffer = [0; 1024];
    while let Ok(read @ 1..) = stderr.read(&mut buffer).await {
        kept.extend_from_slice(&buffer[..read]);
        let excess = kept.len().saturating_sub(MAX_STDERR);
        kept.drain(..excess);
    }
    String::from_utf8_lossy(&kept).trim().to_owned()
}
