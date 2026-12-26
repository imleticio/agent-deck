//! Claude Code, through the user's own `claude` command and its login.
//!
//! Each chat runs `claude --print` with `stream-json` on both sides, in its folder, and resumes its
//! session. The process stays open while the turn runs, so it can be asked for permission and be
//! interrupted, and then waits a while for the next message ([`live`]).

mod live;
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
use tokio::process::Command;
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
use live::{EXIT_TIMEOUT, Launch, Live, Start, Waiting};
use processes::Tree;
use protocol::{Output, Translator};

/// The agent as stored with each conversation.
pub const PROVIDER: &str = "claude";

/// How long `claude --version` and `claude auth status` may take.
const CHECK_TIMEOUT: Duration = Duration::from_secs(10);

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
    /// The processes without a turn. One is added only for a session in `runs`, or with `runs`
    /// locked and the session not there.
    waiting: Arc<Waiting>,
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

/// How a turn ended.
enum Ending {
    Finished,
    SessionNotFound,
    /// The process that waited for it was gone before it had the message.
    Gone,
}

struct Turn {
    launch: Launch,
    /// Every update of a turn belongs to one reply.
    reply: String,
    content: String,
    images: Vec<Image>,
    permission: PermissionLevel,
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

    /// Processes wait `limit` for the next message of their chat, `count` of them at most.
    pub fn waiting(mut self, limit: Duration, count: usize) -> Self {
        self.shared = Arc::new(Shared {
            waiting: Arc::new(Waiting::new(limit, count)),
            ..Shared::default()
        });
        self
    }

    /// What the process of a message is started with.
    async fn launch(
        &self,
        session: &str,
        model: Option<&AgentModelChoice>,
        attachments: &PromptAttachments,
    ) -> AppResult<Launch> {
        Ok(Launch {
            program: self.program.clone(),
            session: session.to_owned(),
            model: model.cloned(),
            side: attachments.side,
            directory: match &attachments.directory {
                Some(directory) => PathBuf::from(directory),
                None => self.scratch().await?,
            },
        })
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
        let launch = self.launch(session, model, attachments).await?;
        let (input, inputs) = mpsc::unbounded_channel();
        let (end, ended) = watch::channel(false);
        let pid = Arc::new(AtomicU32::new(0));
        let tree = Tree::default();
        let turn = Turn {
            launch,
            reply: uuid::Uuid::new_v4().to_string(),
            content: content.to_owned(),
            images: attachments.images.clone(),
            permission: attachments.permission,
            pid: pid.clone(),
            tree: tree.clone(),
        };
        let shared = self.shared.clone();
        // Locked, so the run is there before it can end.
        let mut runs = lock(&self.shared.runs);
        let task = tokio::spawn(async move {
            turn.drive(&shared, inputs).await;
            lock(&shared.runs).remove(&turn.launch.session);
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

    async fn prepare(
        &self,
        session: &str,
        model: Option<&AgentModelChoice>,
        attachments: &PromptAttachments,
    ) -> AppResult<()> {
        let launch = self.launch(session, model, attachments).await?;
        // Locked, so no turn starts meanwhile.
        let runs = lock(&self.shared.runs);
        if !runs.contains_key(session) {
            let start = self.shared.start(session);
            self.shared.waiting.prepare(launch, start);
        }
        Ok(())
    }

    async fn release(&self, session: &str) -> AppResult<()> {
        self.shared.waiting.end(session);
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
        self.shared.waiting.end_all().await;
        Ok(())
    }
}

impl Shared {
    /// What the next process of `session` does with it.
    fn start(&self, session: &str) -> Start {
        if lock(&self.fresh).contains(session) {
            self.start_new(session)
        } else {
            Start::Resume
        }
    }

    fn start_new(&self, session: &str) -> Start {
        let parent = lock(&self.forks).get(session).cloned();
        parent.map_or(Start::New, Start::Fork)
    }

    fn emit(&self, turn: &Turn, part: Option<String>, event: AgentEvent, model: Option<String>) {
        lock(&self.subscribers).retain(|subscriber| {
            subscriber
                .send(Ok(AgentUpdate {
                    session_id: turn.launch.session.clone(),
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
        let session = &self.launch.session;
        let forks = lock(&shared.forks).contains_key(session);
        let start = shared.start(session);
        let resume = matches!(start, Start::Resume);
        let mut ending = Ok(Ending::Gone);
        if let Some(live) = shared.waiting.take(&self.launch).await {
            ending = self.process(shared, &mut inputs, live, true).await;
        }
        if matches!(ending, Ok(Ending::Gone)) {
            ending = self.start(shared, &mut inputs, &start).await;
        }
        if resume && matches!(ending, Ok(Ending::SessionNotFound)) {
            event(AgentEvent::Status {
                text: "Claude no longer has this thread's session. A new one starts, without the \
                       earlier messages."
                    .into(),
            });
            let new = shared.start_new(session);
            ending = self.start(shared, &mut inputs, &new).await;
        }
        match ending {
            Ok(Ending::Finished) => {}
            Ok(Ending::SessionNotFound) if forks => event(AgentEvent::Error {
                message: NOTHING_TO_FORK.into(),
            }),
            Ok(Ending::SessionNotFound | Ending::Gone) => event(AgentEvent::Error {
                message: "Claude could not start the session".into(),
            }),
            Err(message) => event(AgentEvent::Error { message }),
        }
    }

    async fn start(
        &self,
        shared: &Shared,
        inputs: &mut mpsc::UnboundedReceiver<Input>,
        start: &Start,
    ) -> Result<Ending, String> {
        let live = self.launch.start(start).await?;
        self.process(shared, inputs, live, false).await
    }

    /// Runs the turn in `live`, which `waited` for it or was just started. It waits for the next one
    /// if all went well.
    async fn process(
        &self,
        shared: &Shared,
        inputs: &mut mpsc::UnboundedReceiver<Input>,
        mut live: Live,
        waited: bool,
    ) -> Result<Ending, String> {
        self.pid.store(live.child.id().unwrap_or(0), Ordering::SeqCst);
        let tree = &self.tree;
        let tasks = lock(&shared.tasks).get(&self.launch.session).cloned();
        let mut translator = Translator::new(tasks.unwrap_or_default());
        // Requests waiting for the user, whole: what is approved is what was shown.
        let mut waiting: HashMap<String, Value> = HashMap::new();
        // Whether the user told Claude Code to always ask about something; so until it says.
        let mut ask_rules = true;
        let mut deadline: Option<Instant> = None;
        let mut ending = None;
        // Whether it has the message.
        let mut began = false;

        // A process that is already gone is noticed below, when its output ends.
        if self.permission == PermissionLevel::FullAccess {
            live.write(&protocol::settings()).await;
        }
        live.write(&protocol::user(&self.content, &self.images)).await;
        while ending.is_none() {
            let line = tokio::select! {
                line = live.lines.next_line() => match line {
                    Ok(Some(line)) => line,
                    Ok(None) | Err(_) => break,
                },
                Some(input) = inputs.recv() => {
                    match input {
                        Input::Interrupt => {
                            // Before it ends: a command may not end with it.
                            tree.grow(live.child.id()).await;
                            // The turn is over for the user: nothing can be approved in it.
                            waiting.clear();
                            live.write(&protocol::interrupt()).await;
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
                            if !live.write(&message).await {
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
                        began = true;
                        lock(&shared.fresh).remove(&self.launch.session);
                        shared.emit(self, None, AgentEvent::Started, model);
                    }
                    Output::Event { part, event } => {
                        if let AgentEvent::Tasks { tasks } = &*event {
                            lock(&shared.tasks).insert(self.launch.session.clone(), tasks.clone());
                        }
                        shared.emit(self, part, *event, None);
                    }
                    Output::Request { id, request } => {
                        if request["subtype"] != "can_use_tool" {
                            live.write(&protocol::unsupported(&id)).await;
                        } else if deadline.is_some() {
                            // Being stopped: nothing begins, and nobody would answer it.
                        } else if permissions::allows(
                            self.permission,
                            &request,
                            &self.launch.directory,
                            ask_rules,
                        ) {
                            live.write(&protocol::allow(&id, &request["input"])).await;
                        } else if let Some(event) = translator.request(&id, &request) {
                            waiting.insert(id, request);
                            shared.emit(self, None, event, None);
                        } else {
                            let answer = protocol::deny(&id, "The question could not be shown.");
                            live.write(&answer).await;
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
            tree.grow(live.child.id()).await;
            let _ = live.child.start_kill();
            tree.kill().await;
        }
        if deadline.is_none() && matches!(ending, Some(Ok(Ending::Finished))) {
            self.pid.store(0, Ordering::SeqCst);
            shared.waiting.keep(live);
            return Ok(Ending::Finished);
        }
        let (status, stderr) = live.close().await;
        self.pid.store(0, Ordering::SeqCst);
        if deadline.is_some() {
            tree.kill().await;
        }
        match (ending, status) {
            (Some(ending), _) => ending,
            (None, _) if deadline.is_some() => Err("Claude was stopped".into()),
            (None, _) if waited && !began => Ok(Ending::Gone),
            (None, status) => {
                let status = status.map_or_else(String::new, |status| format!(" ({status})"));
                Err(match live::reason(stderr).await {
                    Some(reason) => format!("Claude Code ended early{status}: {reason}"),
                    None => format!("Claude Code ended early{status}"),
                })
            }
        }
    }
}

async fn sleep_until(deadline: Option<Instant>) {
    match deadline {
        Some(deadline) => tokio::time::sleep_until(deadline).await,
        None => std::future::pending().await,
    }
}
