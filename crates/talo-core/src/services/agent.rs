use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, PoisonError};

use futures_util::future::join_all;
use futures_util::{FutureExt, StreamExt};
use tokio::sync::{Mutex, Notify, RwLock, watch};
use tokio::time::{Duration, Instant, timeout, timeout_at};

use crate::agents::{
    AgentAdapter, AgentEvent, AgentInfo, AgentModel, AgentModelChoice, AgentSkill, Answer,
    EventStream, PromptAttachments, PromptContext,
};
use crate::database::{Database, ExternalSession};
use crate::errors::{AppError, AppResult};
use crate::models::{Message, MessageRole, MessageStatus};
use crate::services::persistence;
use crate::services::prompt_context;
use crate::services::turns::{ThreadSnapshot, Turns};

pub use crate::services::turns::AgentNotification;

/// How long an agent may take to stop before it is ended by force.
pub const STOP_LIMIT: Duration = Duration::from_secs(10);

/// How long ending the agents by force may take, when the app closes.
const FORCE_LIMIT: Duration = Duration::from_secs(3);

struct ActiveRun {
    message_id: String,
    agent: Arc<dyn AgentAdapter>,
    /// The agent's session.
    session: String,
    cancelled: AtomicBool,
    cancel_signal: Notify,
    terminal: Mutex<()>,
    /// Held while text is saved and told, so a cancel keeps the last text told.
    saving: Mutex<()>,
    /// Its reply has its last status, or could not be given it.
    ended: AtomicBool,
}

/// What a run needs, checked.
struct Checked {
    agent: Arc<dyn AgentAdapter>,
    session: String,
    attachments: PromptAttachments,
    events: EventStream,
}

/// How the agent itself ended a turn.
enum Ended {
    Completed(String),
    Failed(AppError),
}

pub struct AgentService {
    db: Database,
    /// The first one is for new conversations.
    adapters: Vec<Arc<dyn AgentAdapter>>,
    sessions: Mutex<()>,
    runs: Mutex<HashMap<String, Arc<ActiveRun>>>,
    turns: std::sync::Mutex<Turns>,
    /// The agents' own ids of the replies that started, by session: each one starts once.
    replies: std::sync::Mutex<HashMap<String, HashSet<String>>>,
    /// Held while the messages of a turn are created and its first event is told, so
    /// [`AgentService::thread`] sees both or none.
    starting: Mutex<()>,
    /// Held by every send, so [`AgentService::shutdown`] waits for them.
    sending: RwLock<()>,
    /// The app closes: nothing else is sent.
    closing: watch::Sender<bool>,
}

impl AgentService {
    /// A service with one agent.
    pub fn new(db: Database, adapter: Arc<dyn AgentAdapter>) -> Self {
        Self::with_agents(db, adapter, Vec::new())
    }

    /// New conversations use `default`; those that already have a session with one of `others`
    /// go on with it.
    pub fn with_agents(
        db: Database,
        default: Arc<dyn AgentAdapter>,
        others: Vec<Arc<dyn AgentAdapter>>,
    ) -> Self {
        Self {
            db,
            adapters: std::iter::once(default).chain(others).collect(),
            sessions: Mutex::new(()),
            runs: Mutex::new(HashMap::new()),
            turns: std::sync::Mutex::default(),
            replies: std::sync::Mutex::default(),
            starting: Mutex::new(()),
            sending: RwLock::new(()),
            closing: watch::Sender::new(false),
        }
    }

    async fn storage<T: Send + 'static>(
        &self,
        operation: impl FnOnce(Database) -> AppResult<T> + Send + 'static,
    ) -> AppResult<T> {
        let db = self.db.clone();
        tokio::task::spawn_blocking(move || operation(db))
            .await
            .map_err(|_| AppError::new("storage", "Database task failed"))?
    }

    /// Numbers `event` and tells it. The lock is held meanwhile, so events are told in the order
    /// of their numbers: `emit` must not wait. An event of a reply that ended is dropped.
    fn publish(
        &self,
        conversation_id: &str,
        message_id: &str,
        part_id: Option<String>,
        event: AgentEvent,
        emit: &impl Fn(AgentNotification),
    ) {
        let mut turns = self.turns.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(notification) = turns.record(conversation_id, message_id, part_id, event) {
            emit(notification);
        }
    }

    /// A thread's messages, its turns and the number of the last event they include. Whoever
    /// follows its events applies the ones after that number to it, and ignores the others.
    pub async fn thread(&self, conversation_id: String) -> AppResult<ThreadSnapshot> {
        let _starting = self.starting.lock().await;
        // Before the messages: an event is told after its change is saved, so what is read next
        // includes everything up to here.
        let (last_event, turns) = self
            .turns
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .of(&conversation_id);
        let messages = self
            .storage(move |db| persistence::list_messages(&db, conversation_id))
            .await?;
        Ok(ThreadSnapshot::new(messages, last_event, turns))
    }

    /// The agent of new conversations.
    fn adapter(&self) -> &Arc<dyn AgentAdapter> {
        &self.adapters[0]
    }

    /// The agent of new conversations, by the name to show.
    pub fn name(&self) -> &'static str {
        self.adapter().name()
    }

    /// The agent of a conversation by the name to show, from its
    /// [`agent_id`](crate::models::Conversation::agent_id); without one, that of new ones.
    pub fn name_of(&self, agent_id: Option<&str>) -> &'static str {
        let agent = |id| self.adapters.iter().find(|agent| agent.provider() == id);
        agent_id.and_then(agent).unwrap_or(self.adapter()).name()
    }

    /// Deletes a conversation and its messages, for good; not while its agent works or waits for an
    /// answer (`busy`). No run begins meanwhile: a message on its way finds no conversation.
    pub async fn delete_conversation(&self, conversation_id: String) -> AppResult<()> {
        let runs = self.runs.lock().await;
        if runs.contains_key(&conversation_id) {
            return Err(AppError::new("busy", "Thread already has an active run"));
        }
        self.storage(move |db| persistence::delete_conversation(&db, conversation_id))
            .await
    }

    /// The conversation's session and its agent.
    async fn linked(
        &self,
        conversation_id: String,
    ) -> AppResult<(ExternalSession, Arc<dyn AgentAdapter>)> {
        let providers: Vec<_> = self.adapters.iter().map(|agent| agent.provider()).collect();
        let (index, session) = self
            .storage(move |db| {
                for (index, provider) in providers.into_iter().enumerate() {
                    match db.external_session(&conversation_id, provider) {
                        Err(error) if error.kind == "not_found" => {}
                        result => return result.map(|session| (index, session)),
                    }
                }
                Err(AppError::new("not_found", "External session not found"))
            })
            .await?;
        Ok((session, self.adapters[index].clone()))
    }

    pub async fn status(&self) -> AppResult<AgentInfo> {
        self.adapter().info().await
    }

    pub async fn models(&self) -> AppResult<Vec<AgentModel>> {
        self.adapter().ensure_available().await?;
        self.adapter().models().await
    }

    pub async fn skills(&self, directory: Option<String>) -> AppResult<Vec<AgentSkill>> {
        let directory = directory
            .map(|path| prompt_context::workspace_directory(&path))
            .transpose()?;
        self.adapter().ensure_available().await?;
        self.adapter().skills(directory.as_deref()).await
    }

    pub async fn files(&self, directory: String, query: String) -> AppResult<Vec<String>> {
        let directory = prompt_context::workspace_directory(&directory)?;
        self.adapter().ensure_available().await?;
        let files = self.adapter().files(&directory, &query).await?;
        tokio::task::spawn_blocking(move || prompt_context::available_files(&directory, files))
            .await
            .map_err(|_| AppError::new("storage", "Could not search project files"))
    }

    pub async fn create_session(&self, conversation_id: String) -> AppResult<ExternalSession> {
        let _sessions = self.sessions.lock().await;
        let id = conversation_id.clone();
        let conversation = self
            .storage(move |db| persistence::get_conversation(&db, id))
            .await?;
        match self.linked(conversation_id.clone()).await {
            Ok((_, adapter)) => {
                return Err(AppError::new(
                    "constraint",
                    format!("Thread already has a session with {}", adapter.name()),
                ));
            }
            Err(error) if error.kind == "not_found" => {}
            Err(error) => return Err(error),
        }
        let adapter = self.adapter();
        adapter.ensure_available().await?;
        let external_id = adapter.create_session(&conversation.title).await?;
        let provider = adapter.provider();
        self.storage(move |db| db.link_session(&conversation_id, provider, &external_id))
            .await
    }

    pub async fn get_session(&self, conversation_id: String) -> AppResult<ExternalSession> {
        Ok(self.available_session(conversation_id).await?.0)
    }

    async fn available_session(
        &self,
        conversation_id: String,
    ) -> AppResult<(ExternalSession, Arc<dyn AgentAdapter>)> {
        let (session, adapter) = self.linked(conversation_id).await?;
        adapter.ensure_available().await?;
        let actual = adapter.get_session(&session.external_id).await?;
        if actual != session.external_id {
            return Err(AppError::new(
                "invalid_response",
                format!("{} session ID mismatch", adapter.name()),
            ));
        }
        Ok((session, adapter))
    }

    pub async fn send(
        &self,
        conversation_id: String,
        content: String,
        model: Option<AgentModelChoice>,
        emit: impl Fn(AgentNotification) + Send + Sync,
    ) -> AppResult<Message> {
        self.send_with_context(conversation_id, content, model, None, emit)
            .await
    }

    pub async fn send_with_context(
        &self,
        conversation_id: String,
        content: String,
        model: Option<AgentModelChoice>,
        context: Option<PromptContext>,
        emit: impl Fn(AgentNotification) + Send + Sync,
    ) -> AppResult<Message> {
        if content.trim().is_empty() || content.contains('\0') {
            return Err(AppError::new("validation", "Invalid message content"));
        }
        let _sending = self.sending.read().await;
        let checked = tokio::select! {
            biased;
            () = self.closed() => None,
            checked = self.check(&conversation_id, model.as_ref(), context) => Some(checked),
        };
        let Checked {
            agent,
            session,
            attachments,
            mut events,
        } = match checked {
            Some(Err(error)) if !self.is_closing() => return Err(error),
            Some(Ok(checked)) => checked,
            _ => return Err(self.keep(&conversation_id, content).await),
        };
        let run = self
            .begin(&conversation_id, &content, agent, session, &emit)
            .await?;
        // The stream is subscribed before prompting so even very fast responses are observed.
        let sent = tokio::select! {
            sent = run.agent.send_with_attachments(
                &run.session,
                &content,
                model.as_ref(),
                &attachments,
            ) => sent,
            () = run.cancel_signal.notified() => Ok(()),
        };
        // It was told to stop before it had the message, maybe.
        let late = run.cancelled.load(Ordering::SeqCst);
        let accepted = sent.is_ok();
        let followed = match sent {
            Ok(()) => {
                self.consume(&conversation_id, &run, &mut events, &emit)
                    .await
            }
            Err(error) => Err(error),
        };
        let _terminal = run.terminal.lock().await;
        if run.cancelled.load(Ordering::SeqCst) {
            // A reply that started as it was stopped is not the next one's.
            while let Some(Some(Ok(update))) = events.next().now_or_never() {
                if update.session_id == run.session && update.event == AgentEvent::Started {
                    self.starts(&run.session, update.message_id.as_deref());
                }
            }
            let mut runs = self.runs.lock().await;
            if runs
                .get(&conversation_id)
                .is_some_and(|active| Arc::ptr_eq(active, &run))
            {
                runs.remove(&conversation_id);
            }
            // The lock keeps another run of this session from starting, and being stopped.
            if late && !runs.contains_key(&conversation_id) {
                let _ = self.stop(&run).await;
            }
            return Err(AppError::new("cancelled", "The run was cancelled"));
        }
        let result = self
            .end(&conversation_id, &run, followed, accepted, &emit)
            .await;
        run.ended.store(true, Ordering::SeqCst);
        self.runs.lock().await.remove(&conversation_id);
        result
    }

    /// Whether the reply `message_id` of the agent starts now, not in this session before: an agent
    /// may tell it again, even after its turn.
    fn starts(&self, session: &str, message_id: Option<&str>) -> bool {
        let Some(id) = message_id else {
            return true;
        };
        let mut replies = self.replies.lock().unwrap_or_else(PoisonError::into_inner);
        let started = replies.entry(session.to_owned()).or_default();
        started.insert(id.to_owned())
    }

    fn is_closing(&self) -> bool {
        *self.closing.borrow()
    }

    /// Everything a run needs, with a session if the conversation had none. Nothing is lost if it
    /// is dropped.
    async fn check(
        &self,
        conversation_id: &str,
        model: Option<&AgentModelChoice>,
        context: Option<PromptContext>,
    ) -> AppResult<Checked> {
        let (session, adapter) = match self.available_session(conversation_id.to_owned()).await {
            Err(error) if error.kind == "not_found" => {
                self.create_session(conversation_id.to_owned()).await?;
                self.available_session(conversation_id.to_owned()).await?
            }
            result => result?,
        };
        let attachments = if let Some(mut context) = context {
            context.directory = context
                .directory
                .map(|path| prompt_context::workspace_directory(&path))
                .transpose()?;
            let skills = if context.skills.is_empty() {
                Vec::new()
            } else {
                adapter.skills(context.directory.as_deref()).await?
            };
            tokio::task::spawn_blocking(move || prompt_context::prepare(context, skills))
                .await
                .map_err(|_| AppError::new("storage", "Could not prepare message references"))??
        } else {
            PromptAttachments::default()
        };
        if let Some(choice) = model {
            let models = adapter.models().await?;
            if !models.iter().any(|available| {
                available.provider_id == choice.provider_id
                    && available.model_id == choice.model_id
                    && choice
                        .variant
                        .as_ref()
                        .is_none_or(|variant| available.variants.contains(variant))
            }) {
                return Err(AppError::new(
                    "validation",
                    format!("Selected {} model is no longer available", adapter.name()),
                ));
            }
        }
        let events = adapter.events().await?;
        Ok(Checked {
            agent: adapter,
            session: session.external_id,
            attachments,
            events,
        })
    }

    /// Saves a message with its empty reply.
    async fn create_turn(&self, conversation_id: &str, content: &str) -> AppResult<Message> {
        let (id, content) = (conversation_id.to_owned(), content.to_owned());
        self.storage(move |db| {
            persistence::create_message(
                &db,
                id.clone(),
                MessageRole::User,
                content,
                MessageStatus::Completed,
            )?;
            persistence::create_message(
                &db,
                id,
                MessageRole::Assistant,
                String::new(),
                MessageStatus::Streaming,
            )
        })
        .await
    }

    /// Keeps a message that the agent will not have because the app closes, with its reply as
    /// interrupted. Gives the error of its run.
    async fn keep(&self, conversation_id: &str, content: String) -> AppError {
        let _starting = self.starting.lock().await;
        let kept = async {
            let reply = self.create_turn(conversation_id, &content).await?;
            self.storage(move |db| {
                persistence::update_message(
                    &db,
                    reply.id,
                    String::new(),
                    MessageStatus::Interrupted,
                )
            })
            .await
        };
        match kept.await {
            Ok(_) => AppError::new("cancelled", "agent-deck is closing"),
            Err(error) => error,
        }
    }

    /// Saves the messages of a run and tells its start.
    async fn begin(
        &self,
        conversation_id: &str,
        content: &str,
        agent: Arc<dyn AgentAdapter>,
        session: String,
        emit: &impl Fn(AgentNotification),
    ) -> AppResult<Arc<ActiveRun>> {
        let mut runs = self.runs.lock().await;
        if runs.contains_key(conversation_id) {
            return Err(AppError::new("busy", "Thread already has an active run"));
        }
        // Checked with the lock: the closing stops the runs that are there when it takes it.
        if self.is_closing() {
            return Err(self.keep(conversation_id, content.to_owned()).await);
        }
        let _starting = self.starting.lock().await;
        let draft = self.create_turn(conversation_id, content).await?;
        let run = Arc::new(ActiveRun {
            message_id: draft.id,
            agent,
            session,
            cancelled: AtomicBool::new(false),
            cancel_signal: Notify::new(),
            terminal: Mutex::new(()),
            saving: Mutex::new(()),
            ended: AtomicBool::new(false),
        });
        runs.insert(conversation_id.to_owned(), run.clone());
        self.publish(conversation_id, &run.message_id, None, AgentEvent::Started, emit);
        Ok(run)
    }

    /// Saves how a run that nobody cancelled ended, and tells it. When this app stops following it
    /// (`followed` is an error, or the reply cannot be saved), the agent is told to stop too:
    /// nobody would see what it does. `accepted`: it took the message.
    async fn end(
        &self,
        conversation_id: &str,
        run: &ActiveRun,
        followed: AppResult<Ended>,
        accepted: bool,
        emit: &impl Fn(AgentNotification),
    ) -> AppResult<Message> {
        let id = run.message_id.clone();
        let (mut error, abandoned) = match followed {
            Ok(Ended::Completed(text)) if !text.trim().is_empty() => {
                let saved = self
                    .storage(move |db| {
                        persistence::update_message(&db, id, text, MessageStatus::Completed)
                    })
                    .await;
                match saved {
                    Ok(message) => {
                        self.publish(
                            conversation_id,
                            &message.id,
                            None,
                            AgentEvent::Completed,
                            emit,
                        );
                        return Ok(message);
                    }
                    Err(error) => (error, true),
                }
            }
            Ok(Ended::Completed(_)) => (
                AppError::new(
                    "invalid_response",
                    format!("{} returned an empty response", run.agent.name()),
                ),
                false,
            ),
            Ok(Ended::Failed(error)) => (error, false),
            Err(error) => (error, true),
        };
        if abandoned && self.stop(run).await.is_err() && accepted {
            error.message.push_str(". The agent could not be stopped");
        }
        // What was saved stays; if not even this can be, the turn says that it failed.
        let _ = self
            .mark(conversation_id, run, MessageStatus::Failed)
            .await;
        let event = AgentEvent::Error {
            message: error.message.clone(),
        };
        self.publish(conversation_id, &run.message_id, None, event, emit);
        Err(error)
    }

    /// Gives a run's reply its last status, with the text it has.
    async fn mark(
        &self,
        conversation_id: &str,
        run: &ActiveRun,
        status: MessageStatus,
    ) -> AppResult<()> {
        let (conversation, id) = (conversation_id.to_owned(), run.message_id.clone());
        self.storage(move |db| {
            let content = persistence::list_messages(&db, conversation)?
                .into_iter()
                .find(|message| message.id == id)
                .ok_or_else(|| AppError::new("not_found", "Message not found"))?
                .content;
            persistence::update_message(&db, id, content, status).map(|_| ())
        })
        .await
    }

    /// Follows the agent's events to the end of its turn. An error is this app's: it cannot follow
    /// it any more.
    async fn consume(
        &self,
        conversation_id: &str,
        run: &ActiveRun,
        events: &mut EventStream,
        emit: &impl Fn(AgentNotification),
    ) -> AppResult<Ended> {
        let agent = run.agent.name();
        let tell =
            |part, event| self.publish(conversation_id, &run.message_id, part, event, emit);
        let limits = run.agent.limits();
        let deadline = limits.map(|limits| Instant::now() + limits.total);
        let mut text = String::new();
        let mut parts: HashMap<String, String> = HashMap::new();
        let mut order = Vec::new();
        let mut assistant_id: Option<String> = None;
        let mut response_model: Option<Option<(String, String)>> = None;
        loop {
            if run.cancelled.load(Ordering::SeqCst) {
                return Err(AppError::new("cancelled", "Run cancelled"));
            }
            let next = tokio::select! {
                _ = run.cancel_signal.notified() => return Err(AppError::new("cancelled", "Run cancelled")),
                _ = until(deadline) => {
                    return Err(AppError::new("timeout", format!("{agent} run timed out")));
                }
                _ = until(limits.map(|limits| Instant::now() + limits.silence)) => {
                    return Err(AppError::new("timeout", format!("{agent} stopped sending events")));
                }
                result = events.next() => result.ok_or_else(|| {
                    AppError::new("unavailable", format!("{agent} event stream disconnected"))
                })??,
            };
            if next.session_id != run.session {
                continue;
            }
            if let AgentEvent::Started = next.event {
                let current = next.message_id.is_some() && next.message_id == assistant_id;
                if !current && !self.starts(&run.session, next.message_id.as_deref()) {
                    continue;
                }
                if response_model.as_ref() != Some(&next.response_model) {
                    let id = conversation_id.to_owned();
                    let model = next.response_model.clone();
                    self.storage(move |db| db.set_conversation_model(&id, model.as_ref()))
                        .await?;
                    response_model = Some(next.response_model);
                }
                assistant_id = next.message_id;
                continue;
            }
            match next.event {
                AgentEvent::Delta { text: value }
                    if assistant_id.as_deref() == next.message_id.as_deref()
                        && assistant_id.is_some() =>
                {
                    let id = next.part_id.unwrap_or_else(|| "text".to_owned());
                    if !parts.contains_key(&id) {
                        order.push(id.clone());
                    }
                    let part = parts.entry(id.clone()).or_default();
                    // What this block says now, as a change of what was told of it.
                    let event = if !next.snapshot {
                        part.push_str(&value);
                        AgentEvent::Delta { text: value }
                    } else {
                        let event = match value.strip_prefix(part.as_str()) {
                            Some(added) => AgentEvent::Delta { text: added.into() },
                            None => AgentEvent::Rewritten {
                                text: value.clone(),
                            },
                        };
                        *part = value;
                        event
                    };
                    let current = order
                        .iter()
                        .filter_map(|id| parts.get(id))
                        .cloned()
                        .collect::<String>();
                    if current != text {
                        let _saving = run.saving.lock().await;
                        if run.cancelled.load(Ordering::SeqCst) {
                            continue;
                        }
                        text = current;
                        let reply = run.message_id.clone();
                        let updated = text.clone();
                        let streaming = MessageStatus::Streaming;
                        self.storage(move |db| {
                            persistence::update_message(&db, reply, updated, streaming)
                        })
                        .await?;
                        tell(Some(id), event);
                    }
                }
                AgentEvent::Tool { .. } | AgentEvent::FilesChanged { .. }
                    if assistant_id.is_some()
                        && assistant_id.as_deref() == next.message_id.as_deref() =>
                {
                    tell(None, next.event);
                }
                AgentEvent::Tasks { .. }
                | AgentEvent::Status { .. }
                | AgentEvent::Attention { .. }
                | AgentEvent::Approval { .. }
                | AgentEvent::Question { .. }
                | AgentEvent::Answered { .. }
                | AgentEvent::AttentionResolved { .. }
                    if next.message_id.is_none()
                        || (assistant_id.is_some()
                            && assistant_id.as_deref() == next.message_id.as_deref()) =>
                {
                    tell(None, next.event);
                }
                // A late end of an earlier reply does not end this one.
                AgentEvent::Completed | AgentEvent::Error { .. }
                    if next.message_id.is_some() && next.message_id != assistant_id => {}
                AgentEvent::Completed => return Ok(Ended::Completed(text)),
                AgentEvent::Error { message } => {
                    return Ok(Ended::Failed(AppError::new("unavailable", message)));
                }
                _ => {}
            }
        }
    }

    /// Answers an [`AgentEvent::Approval`] or an [`AgentEvent::Question`] of the conversation's run.
    /// Only the first answer to a request that still waits reaches the agent; any other is an error.
    pub async fn respond(
        &self,
        conversation_id: String,
        request_id: String,
        answer: impl Into<Answer>,
    ) -> AppResult<()> {
        let answer = answer.into();
        let (session, adapter) = self.linked(conversation_id).await?;
        adapter
            .respond(&session.external_id, &request_id, answer)
            .await
    }

    pub async fn cancel(
        &self,
        conversation_id: String,
        emit: impl Fn(AgentNotification),
    ) -> AppResult<()> {
        let run = self
            .runs
            .lock()
            .await
            .get(&conversation_id)
            .cloned()
            .ok_or_else(|| AppError::new("not_found", "No active run"))?;
        let _terminal = run.terminal.lock().await;
        if run.ended.load(Ordering::SeqCst) {
            return Err(AppError::new("not_found", "No active run"));
        }
        run.cancelled.store(true, Ordering::SeqCst);
        run.cancel_signal.notify_one();
        let stopped = self.stop(&run).await;
        let _saving = run.saving.lock().await;
        // Closing ends its processes in any case.
        let (status, event) = if stopped.is_ok() || self.is_closing() {
            (MessageStatus::Interrupted, AgentEvent::Cancelled)
        } else {
            // The user stopped it: what it asked did not expire.
            self.withdraw(&conversation_id, &run.message_id, &emit);
            let message = "The agent could not be stopped".to_owned();
            (MessageStatus::Failed, AgentEvent::Error { message })
        };
        let saved = self.mark(&conversation_id, &run, status).await;
        self.publish(&conversation_id, &run.message_id, None, event, &emit);
        run.ended.store(true, Ordering::SeqCst);
        self.runs.lock().await.remove(&conversation_id);
        stopped.and(saved)
    }

    /// Tells that nothing which reply `message_id` asked waits any more.
    fn withdraw(
        &self,
        conversation_id: &str,
        message_id: &str,
        emit: &impl Fn(AgentNotification),
    ) {
        let (_, turns) = self
            .turns
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .of(conversation_id);
        let requests = turns.last().map_or(&[][..], |turn| &turn.requests);
        for id in requests.iter().filter_map(AgentEvent::request_id) {
            let event = AgentEvent::AttentionResolved { id: id.to_owned() };
            self.publish(conversation_id, message_id, None, event, emit);
        }
    }

    /// Stops every run and ends what the agents started; nothing is sent to them afterwards, only
    /// saved. Each reply is left as interrupted, with its text. What has not stopped after `limit` is ended by force,
    /// so this always returns, a few seconds later at most.
    pub async fn shutdown(&self, limit: Duration) {
        self.closing.send_replace(true);
        let deadline = Instant::now() + limit;
        let runs: Vec<(String, Arc<ActiveRun>)> = timeout_at(deadline, self.runs.lock())
            .await
            .map(|runs| runs.clone().into_iter().collect())
            .unwrap_or_default();
        let stopping = async {
            join_all(runs.iter().map(|(id, _)| self.cancel(id.clone(), |_| {}))).await;
            // A message on its way to its agent, that it takes and is then stopped.
            drop(self.sending.write().await);
            self.shutdown_agents().await;
        };
        if timeout_at(deadline, stopping).await.is_ok() {
            return;
        }
        let ending = async {
            join_all(runs.iter().map(|(id, run)| async move {
                let _ = run.agent.kill(&run.session).await;
                if run.ended.load(Ordering::SeqCst) {
                    return;
                }
                let _ = self.mark(id, run, MessageStatus::Interrupted).await;
                self.publish(id, &run.message_id, None, AgentEvent::Cancelled, &|_| {});
            }))
            .await;
            self.shutdown_agents().await;
        };
        let _ = timeout(FORCE_LIMIT, ending).await;
    }

    async fn shutdown_agents(&self) {
        join_all(self.adapters.iter().map(|agent| agent.shutdown())).await;
    }

    /// Tells a run's agent to stop, and ends it by force if it takes too long. While the app closes
    /// only [`AgentService::shutdown`] says how long that is.
    async fn stop(&self, run: &ActiveRun) -> AppResult<()> {
        let stopped = run.agent.cancel(&run.session);
        if self.is_closing() {
            return stopped.await;
        }
        match timeout(STOP_LIMIT, stopped).await {
            Ok(stopped) => stopped,
            Err(_) => run.agent.kill(&run.session).await,
        }
    }

    /// Waits until the app closes.
    async fn closed(&self) {
        let _ = self.closing.subscribe().wait_for(|closing| *closing).await;
    }
}

/// Waits until `deadline`; forever without one.
async fn until(deadline: Option<Instant>) {
    match deadline {
        Some(deadline) => tokio::time::sleep_until(deadline).await,
        None => std::future::pending().await,
    }
}
