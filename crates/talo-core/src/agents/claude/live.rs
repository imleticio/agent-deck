//! The `claude` processes, and the ones that wait for the next message of their thread: starting
//! one takes most of a second, and ending it as much.
//!
//! A session has one process at most: two would lose messages. So one that waits stays in
//! [`Waiting`] until it is taken or gone, and whoever wants the session waits for that.

use std::collections::HashMap;
use std::ffi::OsString;
use std::path::PathBuf;
use std::process::{ExitStatus, Stdio};
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

use serde_json::Value;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader, Lines};
use tokio::process::{Child, ChildStderr, ChildStdin, ChildStdout};
use tokio::sync::oneshot;
use tokio::task::JoinHandle;
use tokio::time::{Instant, sleep, timeout};

use super::{lock, protocol};
use crate::agents::AgentModelChoice;

/// How long a process may take to end once its input is closed, or after an interrupt.
pub(super) const EXIT_TIMEOUT: Duration = Duration::from_secs(3);

/// How long a process waits for the next message. Each one takes about 200 MB.
pub(super) const WAIT_LIMIT: Duration = Duration::from_secs(10 * 60);

/// How many wait at once; one more ends the one that waited longest.
pub(super) const WAIT_COUNT: usize = 4;

/// How much of the end of stderr is kept to explain a crash.
const MAX_STDERR: usize = 2_000;

/// Tools that need a screen this app does not have yet.
const DISALLOWED_TOOLS: &str = "EnterPlanMode,ExitPlanMode";

/// Changing a file is always asked in a side conversation, also with a rule of the user's that allows it:
/// Claude Code looks at these first.
const SIDE_SETTINGS: &str =
    r#"{"permissions":{"ask":["Edit","MultiEdit","Write","NotebookEdit"]}}"#;

/// What a process does with its session.
pub(super) enum Start {
    New,
    Resume,
    /// It is new, with what was said in this one.
    Fork(String),
}

/// What a process is started with and cannot change later: a message that needs something else
/// needs another process.
#[derive(Clone, PartialEq, Eq)]
pub(super) struct Launch {
    pub program: OsString,
    pub session: String,
    pub model: Option<AgentModelChoice>,
    pub side: bool,
    pub directory: PathBuf,
}

/// A running `claude`. It is killed if it is dropped; [`Live::close`] lets it end well.
pub(super) struct Live {
    launch: Launch,
    pub child: Child,
    stdin: ChildStdin,
    pub lines: Lines<BufReader<ChildStdout>>,
    stderr: JoinHandle<String>,
}

impl Launch {
    pub async fn start(&self, start: &Start) -> Result<Live, String> {
        let mut command = super::command(&self.program).await;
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
        let mut child = command
            // Nothing goes on after its turn, nor wakes the process up while it waits: nobody would
            // see it or answer it.
            .env("CLAUDE_CODE_DISABLE_BACKGROUND_TASKS", "1")
            .env("CLAUDE_CODE_DISABLE_CRON", "1")
            .current_dir(&self.directory)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .map_err(|error| format!("Could not start Claude Code: {error}"))?;
        let (Some(stdin), Some(stdout), Some(stderr)) =
            (child.stdin.take(), child.stdout.take(), child.stderr.take())
        else {
            return Err("Could not talk to Claude Code".into());
        };
        let mut live = Live {
            launch: self.clone(),
            child,
            stdin,
            lines: BufReader::new(stdout).lines(),
            stderr: tokio::spawn(tail(stderr)),
        };
        // A process that is already gone is noticed when its output ends.
        live.write(&protocol::initialize()).await;
        Ok(live)
    }
}

impl Live {
    /// Whether it could be written.
    pub async fn write(&mut self, message: &Value) -> bool {
        write(&mut self.stdin, message).await
    }

    /// Closes its input, which lets it save the session and leave, and waits for that. Gives how it
    /// ended, unless it had to be killed, and its stderr.
    pub async fn close(self) -> (Option<ExitStatus>, JoinHandle<String>) {
        let Self {
            mut child,
            stdin,
            mut lines,
            stderr,
            ..
        } = self;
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
        (status.ok().and_then(Result::ok), stderr)
    }

    /// Returns when it ended, or began to work without being asked.
    async fn idle(&mut self) {
        while let Ok(Some(line)) = self.lines.next_line().await {
            let line = serde_json::from_str::<Value>(&line).unwrap_or_default();
            if line["type"] == "assistant" {
                return;
            }
        }
    }
}

/// Whether it could be written.
pub(super) async fn write(stdin: &mut ChildStdin, message: &Value) -> bool {
    let mut line = message.to_string();
    line.push('\n');
    stdin.write_all(line.as_bytes()).await.is_ok() && stdin.flush().await.is_ok()
}

/// The processes that wait for a message, by session.
pub(super) struct Waiting {
    processes: Mutex<HashMap<String, Entry>>,
    limit: Duration,
    count: usize,
}

struct Entry {
    launch: Launch,
    since: Instant,
    /// `None` once it was told to end; it stays here until it did. Dropped, it ends too.
    stop: Option<oneshot::Sender<Stop>>,
    /// Gives the process if it was taken in time.
    task: JoinHandle<Option<Live>>,
}

enum Stop {
    Take,
    End,
}

impl Default for Waiting {
    fn default() -> Self {
        Self::new(WAIT_LIMIT, WAIT_COUNT)
    }
}

impl Waiting {
    pub fn new(limit: Duration, count: usize) -> Self {
        Self {
            processes: Mutex::default(),
            limit,
            count,
        }
    }

    /// Leaves `live` waiting. Its session must have no other process.
    pub fn keep(self: &Arc<Self>, live: Live) {
        let launch = live.launch.clone();
        self.add(launch, async move { Some(live) });
    }

    /// Starts a process that waits, unless the session has one already.
    pub fn prepare(self: &Arc<Self>, launch: Launch, start: Start) {
        if lock(&self.processes).contains_key(&launch.session) {
            return;
        }
        let starting = launch.clone();
        // If it cannot start, the message says so.
        self.add(launch, async move { starting.start(&start).await.ok() });
    }

    fn add(
        self: &Arc<Self>,
        launch: Launch,
        process: impl Future<Output = Option<Live>> + Send + 'static,
    ) {
        let (stop, stopped) = oneshot::channel();
        let session = launch.session.clone();
        let mut processes = lock(&self.processes);
        // Weak, so none outlives the adapter.
        let task = tokio::spawn(wait(
            Arc::downgrade(self),
            session.clone(),
            self.limit,
            process,
            stopped,
        ));
        let entry = Entry {
            launch,
            since: Instant::now(),
            stop: Some(stop),
            task,
        };
        processes.insert(session, entry);
        let waiting = processes.values_mut().filter(|entry| entry.stop.is_some());
        let mut waiting: Vec<_> = waiting.collect();
        waiting.sort_by_key(|entry| entry.since);
        let extra = waiting.len().saturating_sub(self.count);
        for entry in waiting.into_iter().take(extra) {
            entry.end();
        }
    }

    /// The process that waits for a message with `launch`, if there is one. The session has none
    /// afterwards: one that was started with something else is ended first.
    pub async fn take(&self, launch: &Launch) -> Option<Live> {
        let mut entry = lock(&self.processes).remove(&launch.session)?;
        if entry.launch != *launch {
            entry.end();
        } else if let Some(stop) = entry.stop.take() {
            let _ = stop.send(Stop::Take);
        }
        entry.task.await.ok().flatten()
    }

    /// Tells the session's process to end, without waiting for it.
    pub fn end(&self, session: &str) {
        if let Some(entry) = lock(&self.processes).get_mut(session) {
            entry.end();
        }
    }

    /// Ends every one and waits for them.
    pub async fn end_all(&self) {
        let entries: Vec<_> = lock(&self.processes).drain().map(|(_, entry)| entry).collect();
        let ended = entries.into_iter().map(|mut entry| {
            entry.end();
            entry.task
        });
        futures_util::future::join_all(ended).await;
    }
}

impl Entry {
    fn end(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(Stop::End);
        }
    }
}

/// Holds a process until it is taken; ends it if it is told to, waits longer than `limit` or does
/// anything by itself.
async fn wait(
    waiting: Weak<Waiting>,
    session: String,
    limit: Duration,
    process: impl Future<Output = Option<Live>>,
    stopped: oneshot::Receiver<Stop>,
) -> Option<Live> {
    if let Some(mut live) = process.await {
        let stop = tokio::select! {
            // Taken even if it just ended: whoever takes it notices.
            biased;
            stop = stopped => stop.unwrap_or(Stop::End),
            () = live.idle() => Stop::End,
            () = sleep(limit) => Stop::End,
        };
        if matches!(stop, Stop::Take) {
            return Some(live);
        }
        live.close().await;
    }
    // Only now: until here, the session has a process. If it was taken out already, another one may
    // have its place.
    if let Some(waiting) = waiting.upgrade() {
        let mut processes = lock(&waiting.processes);
        if processes.get(&session).is_some_and(|entry| entry.task.id() == tokio::task::id()) {
            processes.remove(&session);
        }
    }
    None
}

/// Why it ended early, from its stderr. Given up on if something it started keeps that open.
pub(super) async fn reason(stderr: JoinHandle<String>) -> Option<String> {
    let reason = timeout(EXIT_TIMEOUT, stderr).await.ok()?.ok()?;
    (!reason.is_empty()).then_some(reason)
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
