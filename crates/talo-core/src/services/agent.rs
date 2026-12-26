use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, PoisonError};
use std::time::SystemTime;

use futures_util::future::join_all;
use futures_util::{FutureExt, StreamExt};
use tokio::sync::{Mutex, Notify, RwLock, watch};
use tokio::task::JoinHandle;
use tokio::time::{Duration, Instant, timeout, timeout_at};

use crate::agents::{
    AgentAdapter, AgentEvent, AgentInfo, AgentModel, AgentModelChoice, AgentSkill, Answer,
    EventStream, MODELS_UNKNOWN, PermissionLevel, PromptAttachments, PromptContext,
};
use crate::database::{Database, ExternalSession};
use crate::errors::{AppError, AppResult};
use crate::models::{Message, MessageRole, MessageStatus};
use crate::services::images::{self, Image};
use crate::services::persistence;
use crate::services::prompt_context;
use crate::services::saved_turns::{self, Record};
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
    /// Its turn, to save it. Held while a text is saved and told, so a cancel keeps the last one
    /// told, and while its end is.
    saving: Mutex<Record>,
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

/// A change of a turn that is being saved, which waits for the database no more than any other.
/// Nobody has to wait for it: once the turn ends it changes nothing.
type Saving = JoinHandle<AppResult<()>>;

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

    /// Adds `event` to a run's turn and tells it. [`AgentService::consume`] saves it meanwhile.
    fn tell(
        &self,
        conversation_id: &str,
        run: &ActiveRun,
        record: &mut Record,
        part_id: Option<String>,
        mut event: AgentEvent,
        emit: &impl Fn(AgentNotification),
    ) {
        record.limit(&mut event);
        record.add(part_id.as_deref(), &event);
        self.publish(conversation_id, &run.message_id, part_id, event, emit);
    }

    /// Starts to save what changed in a run's turn, if something did. One at a time: what changes
    /// meanwhile goes together in the next one.
    async fn start_saving(&self, run: &ActiveRun) -> Option<Saving> {
        let mut record = run.saving.lock().await;
        if run.cancelled.load(Ordering::SeqCst) {
            return None;
        }
        let changes = record.next_save()?;
        let db = self.db.clone();
        Some(tokio::task::spawn_blocking(move || db.save_turn(&changes)))
    }

    /// What [`AgentService::start_saving`] started ended. If it failed the agent goes on, and it is
    /// tried again with the next change.
    async fn landed(
        &self,
        conversation_id: &str,
        run: &ActiveRun,
        saved: AppResult<()>,
        emit: &impl Fn(AgentNotification),
    ) {
        let mut record = run.saving.lock().await;
        // Its end saves everything, and says whether it could.
        if run.cancelled.load(Ordering::SeqCst) {
            return;
        }
        record.landed(saved.is_ok());
        self.not_saved(conversation_id, run, &mut record, saved, emit);
    }

    /// Tells the first failure to save a turn.
    fn not_saved(
        &self,
        conversation_id: &str,
        run: &ActiveRun,
        record: &mut Record,
        saved: AppResult<()>,
        emit: &impl Fn(AgentNotification),
    ) {
        if let Err(error) = saved
            && record.failed()
        {
            let reason = error.message;
            let event = AgentEvent::NotSaved { reason };
            self.publish(conversation_id, &run.message_id, None, event, emit);
        }
    }

    /// Saves the end of a run, `event`: the last status of its reply, with `text` if there is
    /// another one, and what is left of its turn. Then tells it. If the reply cannot be saved it is
    /// told anyway, unless it is `Completed`.
    async fn finish(
        &self,
        conversation_id: &str,
        run: &ActiveRun,
        record: &mut Record,
        text: Option<String>,
        event: AgentEvent,
        emit: &impl Fn(AgentNotification),
    ) -> AppResult<Message> {
        let took = record.elapsed();
        let changes = record.ending(&event, took);
        let status = match event {
            AgentEvent::Completed => MessageStatus::Completed,
            AgentEvent::Cancelled => MessageStatus::Interrupted,
            _ => MessageStatus::Failed,
        };
        let ended = self
            .storage(move |db| persistence::end_turn(&db, text, status, &changes))
            .await;
        let (message, saved) = match ended {
            Ok((message, saved)) => (Ok(message), saved),
            Err(error) if status == MessageStatus::Completed => return Err(error),
            Err(error) => (Err(error.clone()), Err(error)),
        };
        self.not_saved(conversation_id, run, record, saved, emit);
        self.turns
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .time(conversation_id, &run.message_id, took);
        self.publish(conversation_id, &run.message_id, None, event, emit);
        message
    }

    /// A thread's messages, its turns and the number of the last event they include. Whoever
    /// follows its events applies the ones after that number to it, and ignores the others.
    pub async fn thread(&self, conversation_id: String) -> AppResult<ThreadSnapshot> {
        let starting = self.starting.lock().await;
        // Before the messages: an event is told after the message it changes is saved, so what is
        // read next includes everything up to here.
        let (last_event, turns) = self
            .turns
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .of(&conversation_id);
        let id = conversation_id.clone();
        let messages = self
            .storage(move |db| persistence::list_messages(&db, id))
            .await?;
        // The turns of before this service do not change.
        drop(starting);
        let mut thread = ThreadSnapshot::new(messages, last_event, turns);
        let known = thread
            .turns
            .iter()
            .map(|turn| turn.message_id.clone())
            .collect();
        let (stored, images) = self
            .storage(move |db| {
                let images = images::of(db.directory(), &conversation_id);
                Ok((db.turns(&conversation_id, &known)?, images))
            })
            .await?;
        thread.images = images;
        let mut turns = Vec::new();
        for turn in stored {
            // One without its message started after they were read.
            let reply = thread
                .messages
                .iter()
                .find(|message| message.id == turn.message_id);
            turns.extend(reply.map(|reply| saved_turns::restore(turn, reply)));
        }
        turns.append(&mut thread.turns);
        thread.turns = turns;
        Ok(thread)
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
        self.agent_of(agent_id).name()
    }

    /// As [`AgentService::name_of`], the id that is stored with each conversation.
    pub fn id_of(&self, agent_id: Option<&str>) -> &'static str {
        self.agent_of(agent_id).provider()
    }

    /// As [`AgentService::name_of`], whether its threads can choose their model.
    pub fn picks_models(&self, agent_id: Option<&str>) -> bool {
        self.agent_of(agent_id).picks_models()
    }

    /// As [`AgentService::name_of`], whether its models see images.
    pub fn takes_images(&self, agent_id: Option<&str>) -> bool {
        self.agent_of(agent_id).takes_images()
    }

    /// As [`AgentService::name_of`], the permission levels it can enforce.
    pub fn permission_levels(&self, agent_id: Option<&str>) -> &'static [PermissionLevel] {
        self.agent_of(agent_id).permission_levels()
    }

    /// As [`AgentService::name_of`], whether another conversation can go on from what was said in its
    /// threads ([`Core::create_side_conversation`](crate::Core::create_side_conversation)).
    pub fn forks(&self, agent_id: Option<&str>) -> bool {
        self.agent_of(agent_id).forks()
    }

    fn agent_of(&self, agent_id: Option<&str>) -> &Arc<dyn AgentAdapter> {
        let agent = |id| self.adapters.iter().find(|agent| agent.provider() == id);
        agent_id.and_then(agent).unwrap_or(self.adapter())
    }

    /// Deletes a conversation and its messages, for good; not while its agent works or waits for an
    /// answer (`busy`). No run begins meanwhile: a message on its way finds no conversation. What is
    /// beside it is stopped and goes too.
    pub async fn delete_conversation(&self, conversation_id: String) -> AppResult<()> {
        if !self.runs.lock().await.contains_key(&conversation_id) {
            let id = conversation_id.clone();
            for side in self.storage(move |db| db.sides_of(&id)).await? {
                self.end_side_conversation(side).await?;
            }
        }
        self.delete_idle(conversation_id).await
    }

    /// Stops a side conversation and deletes it. It is not an error that it is gone.
    pub async fn end_side_conversation(&self, conversation_id: String) -> AppResult<()> {
        let id = conversation_id.clone();
        match self.storage(move |db| db.side_of(&id)).await {
            Ok(Some(_)) => {}
            Ok(None) => return Err(AppError::new("validation", "It is a thread of its own")),
            Err(error) if error.kind == "not_found" => return Ok(()),
            Err(error) => return Err(error),
        }
        loop {
            // Without a run there is nothing to stop.
            let _ = self.cancel(conversation_id.clone(), |_| {}).await;
            match self.delete_idle(conversation_id.clone()).await {
                // It began meanwhile, or is about to be over.
                Err(error) if error.kind == "busy" => {
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
                Err(error) if error.kind == "not_found" => return Ok(()),
                result => return result,
            }
        }
    }

    async fn delete_idle(&self, conversation_id: String) -> AppResult<()> {
        let runs = self.runs.lock().await;
        if runs.contains_key(&conversation_id) {
            return Err(AppError::new("busy", "Thread already has an active run"));
        }
        let linked = self.linked(conversation_id.clone()).await;
        self.storage(move |db| {
            persistence::delete_conversation(&db, conversation_id.clone())?;
            images::delete(db.directory(), &conversation_id);
            Ok(())
        })
        .await?;
        if let Ok((session, agent)) = linked {
            let _ = agent.release(&session.external_id).await;
        }
        Ok(())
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

    /// The models of the agent of new conversations.
    pub async fn models(&self) -> AppResult<Vec<AgentModel>> {
        self.models_of(None).await
    }

    /// The models of an agent, by the id that [`AgentService::name_of`] takes.
    pub async fn models_of(&self, agent_id: Option<&str>) -> AppResult<Vec<AgentModel>> {
        let agent = self.agent_of(agent_id);
        agent.ensure_available().await?;
        agent.models().await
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

    /// The conversation's session; that of a side conversation starts from its thread's.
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
        let id = conversation_id.clone();
        let (adapter, external_id) = match self.storage(move |db| db.side_of(&id)).await? {
            Some(thread) => {
                let (session, adapter) = self.linked(thread).await?;
                adapter.ensure_available().await?;
                let external_id = adapter.fork_session(&session.external_id).await?;
                (adapter, external_id)
            }
            None => {
                let adapter = self.adapter().clone();
                adapter.ensure_available().await?;
                let external_id = adapter.create_session(&conversation.title).await?;
                (adapter, external_id)
            }
        };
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

    /// Gets the conversation's agent ready for a message with the same `model` and `context`, so it
    /// is answered sooner. It does nothing without a session yet, while a run is active or in a side
    /// conversation.
    pub async fn prepare(
        &self,
        conversation_id: String,
        model: Option<AgentModelChoice>,
        context: Option<PromptContext>,
    ) -> AppResult<()> {
        let _sending = self.sending.read().await;
        // Held, so it is not deleted, nor a run begins, meanwhile.
        let runs = self.runs.lock().await;
        if self.is_closing() || runs.contains_key(&conversation_id) {
            return Ok(());
        }
        let (session, agent) = match self.linked(conversation_id.clone()).await {
            Err(error) if error.kind == "not_found" => return Ok(()),
            linked => linked?,
        };
        if self.storage(move |db| db.side_of(&conversation_id)).await?.is_some() {
            return Ok(());
        }
        let directory = context.and_then(|context| context.directory);
        let attachments = PromptAttachments {
            directory: directory
                .map(|path| prompt_context::workspace_directory(&path))
                .transpose()?,
            ..PromptAttachments::default()
        };
        agent
            .prepare(&session.external_id, model.as_ref(), &attachments)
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
        let images = context.as_ref().map(|context| context.images.clone());
        let images = images.unwrap_or_default();
        let started = SystemTime::now();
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
            _ => return Err(self.keep(&conversation_id, content, &images).await),
        };
        let run = self
            .begin(
                &conversation_id,
                (&content, &images),
                agent,
                session,
                started,
                &emit,
            )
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
        let mut context = context.unwrap_or_default();
        if !context.images.is_empty() && !adapter.takes_images() {
            return Err(AppError::new("validation", images::UNSUPPORTED));
        }
        let id = conversation_id.to_owned();
        let side = self.storage(move |db| db.side_of(&id)).await?.is_some();
        if side {
            context.permission = Some(PermissionLevel::AskFirst);
        }
        if context.permission.is_none() {
            let id = conversation_id.to_owned();
            let conversation = self
                .storage(move |db| persistence::get_conversation(&db, id))
                .await?;
            context.permission = Some(conversation.permission);
        }
        let mut attachments = {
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
        };
        attachments.side = side;
        if let Some(choice) = model {
            let offered = |available: &AgentModel| {
                available.provider_id == choice.provider_id
                    && available.model_id == choice.model_id
                    && choice
                        .variant
                        .as_ref()
                        .is_none_or(|variant| available.variants.contains(variant))
            };
            let gone = match adapter.models().await {
                Ok(models) => !models.iter().any(offered),
                // The agent itself says if it does not have it.
                Err(error) if error.kind == MODELS_UNKNOWN => false,
                Err(error) => return Err(error),
            };
            if gone {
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

    /// Saves a message and its images with its empty reply.
    async fn create_turn(
        &self,
        conversation_id: &str,
        content: &str,
        images: &[Image],
    ) -> AppResult<Message> {
        let (id, content) = (conversation_id.to_owned(), content.to_owned());
        let images = images.to_vec();
        self.storage(move |db| {
            // First: a message is not saved without its images.
            let staged = images::stage(db.directory(), &id, &images)?;
            let message = persistence::create_message(
                &db,
                id.clone(),
                MessageRole::User,
                content,
                MessageStatus::Completed,
            )?;
            if let Some(staged) = staged {
                staged.give(&message.id)?;
            }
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
    async fn keep(&self, conversation_id: &str, content: String, images: &[Image]) -> AppError {
        let _starting = self.starting.lock().await;
        let kept = async {
            let reply = self.create_turn(conversation_id, &content, images).await?;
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
            Ok(_) => AppError::new("cancelled", "Talo is closing"),
            Err(error) => error,
        }
    }

    /// Saves the messages of a run and tells its start.
    async fn begin(
        &self,
        conversation_id: &str,
        (content, images): (&str, &[Image]),
        agent: Arc<dyn AgentAdapter>,
        session: String,
        started: SystemTime,
        emit: &impl Fn(AgentNotification),
    ) -> AppResult<Arc<ActiveRun>> {
        let mut runs = self.runs.lock().await;
        if runs.contains_key(conversation_id) {
            return Err(AppError::new("busy", "Thread already has an active run"));
        }
        // Checked with the lock: the closing stops the runs that are there when it takes it.
        if self.is_closing() {
            return Err(self.keep(conversation_id, content.to_owned(), images).await);
        }
        let _starting = self.starting.lock().await;
        let draft = self.create_turn(conversation_id, content, images).await?;
        let record = Record::new(conversation_id.to_owned(), draft.id.clone(), started);
        let run = Arc::new(ActiveRun {
            message_id: draft.id,
            agent,
            session,
            cancelled: AtomicBool::new(false),
            cancel_signal: Notify::new(),
            terminal: Mutex::new(()),
            saving: Mutex::new(record),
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
        let mut record = run.saving.lock().await;
        let (mut error, abandoned) = match followed {
            Ok(Ended::Completed(text)) if !text.trim().is_empty() => {
                let event = AgentEvent::Completed;
                match self
                    .finish(conversation_id, run, &mut record, Some(text), event, emit)
                    .await
                {
                    Ok(message) => return Ok(message),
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
        let event = AgentEvent::Error {
            message: error.message.clone(),
        };
        let _ = self
            .finish(conversation_id, run, &mut record, None, event, emit)
            .await;
        Err(error)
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
        let limits = run.agent.limits();
        let deadline = limits.map(|limits| Instant::now() + limits.total);
        let mut text = String::new();
        let mut parts: HashMap<String, String> = HashMap::new();
        let mut order = Vec::new();
        let mut assistant_id: Option<String> = None;
        let mut response_model: Option<Option<(String, String)>> = None;
        let mut saving = None;
        loop {
            if run.cancelled.load(Ordering::SeqCst) {
                return Err(AppError::new("cancelled", "Run cancelled"));
            }
            if saving.is_none() {
                saving = self.start_saving(run).await;
            }
            let silence = limits.map(|limits| Instant::now() + limits.silence);
            let next = loop {
                tokio::select! {
                    _ = run.cancel_signal.notified() => return Err(AppError::new("cancelled", "Run cancelled")),
                    _ = until(deadline) => {
                        return Err(AppError::new("timeout", format!("{agent} run timed out")));
                    }
                    _ = until(silence) => {
                        return Err(AppError::new("timeout", format!("{agent} stopped sending events")));
                    }
                    saved = finished(&mut saving), if saving.is_some() => {
                        self.landed(conversation_id, run, saved, emit).await;
                        saving = self.start_saving(run).await;
                    }
                    result = events.next() => break result.ok_or_else(|| {
                        AppError::new("unavailable", format!("{agent} event stream disconnected"))
                    })??,
                }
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
                    let reply = run.message_id.clone();
                    self.storage(move |db| db.set_answering_model(&id, &reply, model.as_ref()))
                        .await?;
                    if let Some((_, id)) = next.response_model.clone() {
                        self.act(conversation_id, run, AgentEvent::Model { id }, emit).await;
                    }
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
                        let mut record = run.saving.lock().await;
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
                        self.tell(conversation_id, run, &mut record, Some(id), event, emit);
                    }
                }
                AgentEvent::Tool { .. } | AgentEvent::FilesChanged { .. }
                    if assistant_id.is_some()
                        && assistant_id.as_deref() == next.message_id.as_deref() =>
                {
                    self.act(conversation_id, run, next.event, emit).await;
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
                    self.act(conversation_id, run, next.event, emit).await;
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

    /// Tells something that the agent did, unless the run was stopped.
    async fn act(
        &self,
        conversation_id: &str,
        run: &ActiveRun,
        event: AgentEvent,
        emit: &impl Fn(AgentNotification),
    ) {
        let mut record = run.saving.lock().await;
        if !run.cancelled.load(Ordering::SeqCst) {
            self.tell(conversation_id, run, &mut record, None, event, emit);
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
        let mut record = run.saving.lock().await;
        // Closing ends its processes in any case.
        let event = if stopped.is_ok() || self.is_closing() {
            AgentEvent::Cancelled
        } else {
            // The user stopped it: what it asked did not expire.
            self.withdraw(&conversation_id, &run, &mut record, &emit);
            let message = "The agent could not be stopped".to_owned();
            AgentEvent::Error { message }
        };
        let saved = self
            .finish(&conversation_id, &run, &mut record, None, event, &emit)
            .await
            .map(|_| ());
        run.ended.store(true, Ordering::SeqCst);
        self.runs.lock().await.remove(&conversation_id);
        stopped.and(saved)
    }

    /// Tells that nothing which a run asked waits any more. It is saved with its end.
    fn withdraw(
        &self,
        conversation_id: &str,
        run: &ActiveRun,
        record: &mut Record,
        emit: &impl Fn(AgentNotification),
    ) {
        let requests = record.requests().iter().filter_map(AgentEvent::request_id);
        let requests: Vec<String> = requests.map(str::to_owned).collect();
        for id in requests {
            let event = AgentEvent::AttentionResolved { id };
            record.add(None, &event);
            self.publish(conversation_id, &run.message_id, None, event, emit);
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
                let mut record = run.saving.lock().await;
                let event = AgentEvent::Cancelled;
                let _ = self
                    .finish(id, run, &mut record, None, event, &|_| {})
                    .await;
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

/// How `saving` went; forever without one.
async fn finished(saving: &mut Option<Saving>) -> AppResult<()> {
    match saving {
        Some(saving) => saving
            .await
            .unwrap_or_else(|_| Err(AppError::new("storage", "Database task failed"))),
        None => std::future::pending().await,
    }
}

/// Waits until `deadline`; forever without one.
async fn until(deadline: Option<Instant>) {
    match deadline {
        Some(deadline) => tokio::time::sleep_until(deadline).await,
        None => std::future::pending().await,
    }
}
