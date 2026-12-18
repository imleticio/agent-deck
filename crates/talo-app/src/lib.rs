//! Talo's native app (HU #13): a sidebar with the projects and conversations of `talo-core`, and
//! the open conversation in the central panel, where you chat with the agent (OpenCode).
//!
//! The app is the usual iced triple, state ([`App`]) + [`Message`] + [`App::update`], plus
//! [`App::view`]. Every effect is a [`Task`] whose output goes back through `update`, so tests
//! drive the app without opening a window.

use std::collections::HashSet;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

use iced::futures::channel::mpsc;
use iced::futures::{SinkExt, StreamExt};
use iced::keyboard::{self, key};
use iced::widget::text_editor::{self, Binding, KeyPress};
use iced::widget::{button, column, container, row, rule, scrollable, text};
use iced::{Element, Fill, Subscription, Task, font};
use talo_core::Core;
use talo_core::agents::AgentEvent;
use talo_core::models::{
    Conversation, Message as ChatMessage, MessageRole, MessageStatus, Project,
};

/// Sidebar heading for the conversations that belong to no project.
pub const UNASSIGNED: &str = "Sin proyecto";

/// Data directory: `TALO_DATA_DIR` when set (pass `std::env::var_os("TALO_DATA_DIR")`), else
/// talo-core's [`default_data_dir`](talo_core::default_data_dir), the one the Tauri Talo uses.
pub fn data_dir(override_dir: Option<OsString>) -> Option<PathBuf> {
    override_dir
        .map(PathBuf::from)
        .or_else(talo_core::default_data_dir)
}

/// What the sidebar lists: each project with its conversations, then those without a project.
#[derive(Debug, Clone, Default)]
pub struct Sidebar {
    pub projects: Vec<ProjectEntry>,
    pub unassigned: Vec<Conversation>,
}

#[derive(Debug, Clone)]
pub struct ProjectEntry {
    pub project: Project,
    pub conversations: Vec<Conversation>,
}

impl Sidebar {
    fn conversation(&self, id: &str) -> Option<&Conversation> {
        self.projects
            .iter()
            .flat_map(|entry| &entry.conversations)
            .chain(&self.unassigned)
            .find(|conversation| conversation.id == id)
    }
}

/// The conversation open in the central panel.
#[derive(Debug, Clone)]
pub struct Chat {
    pub conversation: Conversation,
    /// Ordered by `sequence`.
    pub messages: Vec<ChatMessage>,
    /// One line per tool, task list, status or attention event of the current run.
    pub activity: Vec<String>,
    /// Why the messages could not be loaded or sent.
    pub error: Option<String>,
}

#[derive(Debug, Clone)]
pub enum Message {
    SidebarLoaded(Result<Sidebar, String>),
    /// Result of the startup `agents().status()` check: the banner text, if OpenCode is not
    /// available.
    AgentStatus(Option<String>),
    /// A click on a sidebar conversation (its id).
    Open(String),
    MessagesLoaded {
        conversation_id: String,
        result: Result<Vec<ChatMessage>, String>,
    },
    /// An action in the message field.
    Edit(text_editor::Action),
    /// Enter or the `Enviar` button.
    Send,
    /// Esc or the `Detener` button.
    Stop,
    /// An event from the `send_with_context` callback.
    Agent {
        conversation_id: String,
        event: AgentEvent,
    },
    /// A run ended; `error` is `None` when it completed or was cancelled.
    Finished {
        conversation_id: String,
        error: Option<String>,
    },
    /// `cancel` returned; the error, if it failed.
    Cancelled {
        conversation_id: String,
        error: Option<String>,
    },
}

pub struct App {
    core: Option<Core>,
    sidebar: Sidebar,
    chat: Option<Chat>,
    composer: text_editor::Content,
    /// Conversations with a run in progress.
    running: HashSet<String>,
    agent_error: Option<String>,
    error: Option<String>,
}

impl App {
    /// Opens the data in `data_dir`, starts loading the sidebar and checks OpenCode. If there is
    /// no data dir or it cannot be opened, the app starts anyway and shows the error.
    pub fn new(data_dir: Option<PathBuf>) -> (Self, Task<Message>) {
        let mut app = Self {
            core: None,
            sidebar: Sidebar::default(),
            chat: None,
            composer: text_editor::Content::new(),
            running: HashSet::new(),
            agent_error: None,
            error: None,
        };
        let Some(data_dir) = data_dir else {
            app.error = Some("No se encontró la carpeta de datos del usuario".into());
            return (app, Task::none());
        };
        match Core::initialize(data_dir.clone()) {
            Ok(core) => {
                let task = Task::batch([
                    Task::perform(load_sidebar(core.clone()), Message::SidebarLoaded),
                    Task::perform(agent_status(core.clone()), Message::AgentStatus),
                ]);
                app.core = Some(core);
                (app, task)
            }
            Err(error) => {
                app.error = Some(format!(
                    "No se pudieron abrir los datos de Talo en {}: {error}",
                    data_dir.display()
                ));
                (app, Task::none())
            }
        }
    }

    pub fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::SidebarLoaded(Ok(sidebar)) => self.sidebar = sidebar,
            Message::SidebarLoaded(Err(error)) => self.error = Some(error),
            Message::AgentStatus(error) => self.agent_error = error,
            Message::Open(id) => {
                let Some(conversation) = self.sidebar.conversation(&id) else {
                    return Task::none();
                };
                self.chat = Some(Chat {
                    conversation: conversation.clone(),
                    messages: Vec::new(),
                    activity: Vec::new(),
                    error: None,
                });
                return self.load_messages(id);
            }
            Message::MessagesLoaded {
                conversation_id,
                result,
            } => {
                if let Some(chat) = self.open_chat(&conversation_id) {
                    match result {
                        Ok(mut messages) => {
                            messages.sort_by_key(|message| message.sequence);
                            chat.messages = messages;
                        }
                        Err(error) => chat.error = Some(error),
                    }
                }
            }
            Message::Edit(action) => self.composer.perform(action),
            Message::Send => return self.send(),
            Message::Stop => {
                let (Some(core), Some(id)) = (&self.core, self.selected()) else {
                    return Task::none();
                };
                if !self.running.contains(id) {
                    return Task::none();
                }
                let (core, id) = (core.clone(), id.to_owned());
                return Task::perform(
                    async move {
                        let result = core.agents().cancel(id.clone(), |_| {}).await;
                        (id, result.err().map(|error| error.to_string()))
                    },
                    |(conversation_id, error)| Message::Cancelled {
                        conversation_id,
                        error,
                    },
                );
            }
            Message::Agent {
                conversation_id,
                event,
            } => {
                if let Some(chat) = self.open_chat(&conversation_id) {
                    match event {
                        AgentEvent::Delta { text } => {
                            if let Some(reply) = chat.messages.last_mut().filter(|message| {
                                matches!(message.role, MessageRole::Assistant)
                                    && message.status == MessageStatus::Streaming
                            }) {
                                reply.content.push_str(&text);
                            }
                        }
                        event => chat.activity.extend(activity_line(&event)),
                    }
                }
            }
            Message::Finished {
                conversation_id,
                error,
            } => {
                self.running.remove(&conversation_id);
                if let Some(chat) = self.open_chat(&conversation_id) {
                    chat.error =
                        error.map(|error| format!("No se pudo enviar el mensaje: {error}"));
                    // Show what was saved, not what was streamed.
                    return self.load_messages(conversation_id);
                }
            }
            Message::Cancelled {
                conversation_id,
                error: Some(error),
            } => {
                if let Some(chat) = self.open_chat(&conversation_id) {
                    chat.error = Some(format!("No se pudo detener: {error}"));
                }
            }
            Message::Cancelled { error: None, .. } => {}
        }
        Task::none()
    }

    /// The open chat, if it is `conversation_id`; results for another conversation are dropped.
    fn open_chat(&mut self, conversation_id: &str) -> Option<&mut Chat> {
        self.chat
            .as_mut()
            .filter(|chat| chat.conversation.id == conversation_id)
    }

    fn load_messages(&self, id: String) -> Task<Message> {
        let Some(core) = self.core.clone() else {
            return Task::none();
        };
        Task::perform(
            async move {
                let result = core
                    .list_messages(id.clone())
                    .await
                    .map_err(|error| format!("No se pudieron cargar los mensajes: {error}"));
                (id, result)
            },
            |(conversation_id, result)| Message::MessagesLoaded {
                conversation_id,
                result,
            },
        )
    }

    fn send(&mut self) -> Task<Message> {
        let content = self.composer.text().trim().to_owned();
        if !self.can_send() || content.is_empty() {
            return Task::none();
        }
        let (Some(core), Some(chat)) = (self.core.clone(), self.chat.as_mut()) else {
            return Task::none();
        };
        let id = chat.conversation.id.clone();
        // My message and the empty reply show at once; storage replaces them when the run ends.
        let next = chat
            .messages
            .last()
            .map_or(1, |message| message.sequence + 1);
        for (offset, role, value, status) in [
            (
                0,
                MessageRole::User,
                content.clone(),
                MessageStatus::Completed,
            ),
            (
                1,
                MessageRole::Assistant,
                String::new(),
                MessageStatus::Streaming,
            ),
        ] {
            chat.messages.push(ChatMessage {
                id: String::new(),
                conversation_id: id.clone(),
                sequence: next + offset,
                role,
                content: value,
                status,
                created_at: String::new(),
                updated_at: String::new(),
            });
        }
        chat.activity.clear();
        chat.error = None;
        self.composer = text_editor::Content::new();
        self.running.insert(id.clone());
        Task::stream(run_agent(core, id, content))
    }

    /// Esc anywhere stops the open conversation's run (the message field handles its own Esc).
    pub fn subscription(&self) -> Subscription<Message> {
        keyboard::listen().filter_map(|event| match event {
            keyboard::Event::KeyPressed {
                key: keyboard::Key::Named(key::Named::Escape),
                ..
            } => Some(Message::Stop),
            _ => None,
        })
    }

    pub fn view(&self) -> Element<'_, Message> {
        let selected = self.selected();
        let mut list = column![].spacing(4);
        for entry in &self.sidebar.projects {
            list = list.push(text(&entry.project.name).size(15));
            list = list.extend(
                entry
                    .conversations
                    .iter()
                    .map(|conversation| conversation_item(conversation, selected)),
            );
        }
        list = list.push(text(UNASSIGNED).size(15));
        list = list.extend(
            self.sidebar
                .unassigned
                .iter()
                .map(|conversation| conversation_item(conversation, selected)),
        );
        let sidebar = container(scrollable(list.padding(12)))
            .width(260)
            .height(Fill);

        let mut center = column![].spacing(12);
        if let Some(banner) = &self.agent_error {
            center = center.push(text(banner));
        }
        let center = center.push(match (&self.error, &self.chat) {
            (Some(error), _) => text(error).into(),
            (None, Some(chat)) => self.chat_view(chat),
            (None, None) => Element::from(text("")),
        });
        row![
            sidebar,
            rule::vertical(1),
            container(center).padding(12).width(Fill)
        ]
        .into()
    }

    fn chat_view<'a>(&'a self, chat: &'a Chat) -> Element<'a, Message> {
        let bold = font::Font {
            weight: font::Weight::Bold,
            ..font::Font::DEFAULT
        };
        let mut header = column![text(&chat.conversation.title).size(20)].spacing(2);
        if let Some(location) = location(&chat.conversation) {
            header = header.push(text(location).size(13));
        }
        let mut messages = column![].spacing(12);
        for message in &chat.messages {
            let mut author = row![text(role_label(message.role)).font(bold)].spacing(8);
            if let Some(label) = status_label(message.status) {
                author = author.push(text(label).size(12));
            }
            let entry = column![author, text(&message.content)].spacing(2);
            // Replies are indented so user and assistant read apart.
            let indent = if matches!(message.role, MessageRole::User) {
                0.0
            } else {
                24.0
            };
            messages = messages.push(container(entry).padding(iced::Padding::ZERO.left(indent)));
        }
        messages = messages.extend(
            chat.activity
                .iter()
                .map(|line| Element::from(text(line).size(12))),
        );
        if let Some(error) = &chat.error {
            messages = messages.push(text(error));
        }

        let mut composer = iced::widget::text_editor(&self.composer)
            .placeholder("Escribe un mensaje…")
            .height(80)
            .key_binding(composer_binding);
        if self.can_send() {
            composer = composer.on_action(Message::Edit);
        }
        let action = if self.is_running() {
            button("Detener").on_press(Message::Stop)
        } else {
            button("Enviar").on_press_maybe(self.can_send().then_some(Message::Send))
        };
        column![
            header,
            rule::horizontal(1),
            scrollable(messages).height(Fill),
            row![composer, action].spacing(8)
        ]
        .spacing(12)
        .into()
    }

    pub fn sidebar(&self) -> &Sidebar {
        &self.sidebar
    }

    /// The open conversation, if any.
    pub fn chat(&self) -> Option<&Chat> {
        self.chat.as_ref()
    }

    /// Id of the open conversation, highlighted in the sidebar.
    pub fn selected(&self) -> Option<&str> {
        self.chat.as_ref().map(|chat| chat.conversation.id.as_str())
    }

    /// Text of the message field.
    pub fn composer_text(&self) -> String {
        self.composer.text()
    }

    /// Whether the open conversation has a run in progress.
    pub fn is_running(&self) -> bool {
        self.selected().is_some_and(|id| self.running.contains(id))
    }

    /// Whether a message can be sent now: a conversation is open, OpenCode is available and the
    /// conversation is not running.
    pub fn can_send(&self) -> bool {
        self.core.is_some()
            && self.agent_error.is_none()
            && self.chat.is_some()
            && !self.is_running()
    }

    /// The `OpenCode no está disponible: <error>` banner, if shown.
    pub fn agent_error(&self) -> Option<&str> {
        self.agent_error.as_deref()
    }

    /// The error shown in the window, if any.
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }
}

/// Key bindings of the message field: Enter sends, Shift+Enter breaks the line (the default
/// binding), Esc stops the run.
pub fn composer_binding(press: KeyPress) -> Option<Binding<Message>> {
    if matches!(press.status, text_editor::Status::Focused { .. }) {
        match press.key.as_ref() {
            keyboard::Key::Named(key::Named::Enter) if !press.modifiers.shift() => {
                return Some(Binding::Custom(Message::Send));
            }
            keyboard::Key::Named(key::Named::Escape) => {
                return Some(Binding::Custom(Message::Stop));
            }
            _ => {}
        }
    }
    Binding::from_key_press(press)
}

/// Runs `send_with_context` and yields each callback event, then [`Message::Finished`].
///
/// The callback is synchronous and runs on talo-core's task, so it only pushes into an unbounded
/// channel; the stream forwards that channel to iced while the send runs, and `Finished` comes
/// after the last event.
fn run_agent(
    core: Core,
    conversation_id: String,
    content: String,
) -> impl iced::futures::Stream<Item = Message> {
    iced::stream::channel(100, async move |mut output: mpsc::Sender<Message>| {
        let (events, mut received) = mpsc::unbounded();
        let id = conversation_id.clone();
        let send = async move {
            // The first message of a conversation needs an OpenCode session.
            match core.agents().create_session(id.clone()).await {
                Err(error) if error.kind != "constraint" => return Err(error),
                _ => {}
            }
            core.agents()
                .send_with_context(id, content, None, None, move |update| {
                    let _ = events.unbounded_send(Message::Agent {
                        conversation_id: update.conversation_id,
                        event: update.event,
                    });
                })
                .await
        };
        let forward = async {
            while let Some(message) = received.next().await {
                let _ = output.send(message).await;
            }
        };
        let (result, ()) = iced::futures::join!(send, forward);
        let error = match result {
            Err(error) if error.kind != "cancelled" => Some(error.to_string()),
            _ => None,
        };
        let _ = output
            .send(Message::Finished {
                conversation_id,
                error,
            })
            .await;
    })
}

/// One line for the agent events shown as text (tool, task list, status, attention).
fn activity_line(event: &AgentEvent) -> Option<String> {
    match event {
        AgentEvent::Tool { title, name, .. } => {
            Some(if title.is_empty() { name } else { title }.clone())
        }
        AgentEvent::Tasks { tasks } => Some(format!(
            "Tareas: {}",
            tasks
                .iter()
                .map(|task| task.label.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        )),
        AgentEvent::Status { text } => Some(text.clone()),
        AgentEvent::Attention { title, .. } => Some(title.clone()),
        _ => None,
    }
}

/// Banner text when OpenCode is not available, from `agents().status()`.
///
/// `status()` only reports; it fails rarely. When it says OpenCode is neither running nor
/// installed, `models()` asks talo-core for the reason (it does not start anything when the
/// binary is missing). An installed but stopped OpenCode is started by talo-core on first send.
async fn agent_status(core: Core) -> Option<String> {
    let reason = match core.agents().status().await {
        Err(error) => error.to_string(),
        Ok(info) if !info.available && !info.installed => {
            core.agents().models().await.err()?.to_string()
        }
        Ok(_) => return None,
    };
    Some(format!("OpenCode no está disponible: {reason}"))
}

/// Header line under the title: the repo (with `~` for `$HOME`) and the branch, e.g.
/// `~/dev/api · main`. `None` without a repo.
pub fn location(conversation: &Conversation) -> Option<String> {
    let path = conversation.repository_path.as_deref()?;
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let shown = match home
        .as_deref()
        .and_then(|home| Path::new(path).strip_prefix(home).ok())
    {
        Some(rest) if rest.as_os_str().is_empty() => "~".to_owned(),
        Some(rest) => format!("~/{}", rest.display()),
        None => path.to_owned(),
    };
    Some(match &conversation.branch {
        Some(branch) => format!("{shown} · {branch}"),
        None => shown,
    })
}

/// Who wrote a message, as shown above it.
pub fn role_label(role: MessageRole) -> &'static str {
    match role {
        MessageRole::User => "Tú",
        MessageRole::Assistant => "Asistente",
        MessageRole::System => "Sistema",
        MessageRole::Tool => "Herramienta",
    }
}

/// Label shown next to a message's role: `Interrumpido` for an interrupted message.
pub fn status_label(status: MessageStatus) -> Option<&'static str> {
    match status {
        MessageStatus::Interrupted => Some("Interrumpido"),
        MessageStatus::Completed | MessageStatus::Streaming | MessageStatus::Failed => None,
    }
}

fn conversation_item<'a>(
    conversation: &'a Conversation,
    selected: Option<&str>,
) -> Element<'a, Message> {
    let style = if selected == Some(conversation.id.as_str()) {
        button::primary
    } else {
        button::text
    };
    button(text(&conversation.title).size(13))
        .width(Fill)
        .padding([2, 12])
        .style(style)
        .on_press(Message::Open(conversation.id.clone()))
        .into()
}

/// Loads the projects (`list_projects`), the conversations of each one
/// (`list_conversations(Some(id))`) and the conversations without a project.
pub async fn load_sidebar(core: Core) -> Result<Sidebar, String> {
    let error =
        |error: talo_core::errors::AppError| format!("No se pudo cargar la sidebar: {error}");
    let mut projects = Vec::new();
    for project in core.list_projects().await.map_err(error)? {
        let conversations = core
            .list_conversations(Some(project.id.clone()))
            .await
            .map_err(error)?;
        projects.push(ProjectEntry {
            project,
            conversations,
        });
    }
    // `list_conversations(None)` lists every conversation, so keep those without a project.
    let unassigned = core
        .list_conversations(None)
        .await
        .map_err(error)?
        .into_iter()
        .filter(|conversation| conversation.project_id.is_none())
        .collect();
    Ok(Sidebar {
        projects,
        unassigned,
    })
}
