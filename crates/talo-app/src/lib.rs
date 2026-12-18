//! Talo's native app (HU #13): a sidebar with the projects and conversations of `talo-core`, and
//! the open conversation in the central panel.
//!
//! The app is the usual iced triple, state ([`App`]) + [`Message`] + [`App::update`], plus
//! [`App::view`]. Every effect is a [`Task`] whose output goes back through `update`, so tests
//! drive the app without opening a window.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use iced::widget::{button, column, container, row, rule, scrollable, text};
use iced::{Element, Fill, Task, font};
use talo_core::Core;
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
    /// Why the messages could not be loaded.
    pub error: Option<String>,
}

#[derive(Debug, Clone)]
pub enum Message {
    SidebarLoaded(Result<Sidebar, String>),
    /// A click on a sidebar conversation (its id).
    Open(String),
    MessagesLoaded {
        conversation_id: String,
        result: Result<Vec<ChatMessage>, String>,
    },
}

pub struct App {
    core: Option<Core>,
    sidebar: Sidebar,
    chat: Option<Chat>,
    error: Option<String>,
}

impl App {
    /// Opens the data in `data_dir` and starts loading the sidebar. If there is no data dir or
    /// it cannot be opened, the app starts anyway and shows the error.
    pub fn new(data_dir: Option<PathBuf>) -> (Self, Task<Message>) {
        let mut app = Self {
            core: None,
            sidebar: Sidebar::default(),
            chat: None,
            error: None,
        };
        let Some(data_dir) = data_dir else {
            app.error = Some("No se encontró la carpeta de datos del usuario".into());
            return (app, Task::none());
        };
        match Core::initialize(data_dir.clone()) {
            Ok(core) => {
                let task = Task::perform(load_sidebar(core.clone()), Message::SidebarLoaded);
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
            Message::Open(id) => {
                let (Some(core), Some(conversation)) = (&self.core, self.sidebar.conversation(&id))
                else {
                    return Task::none();
                };
                self.chat = Some(Chat {
                    conversation: conversation.clone(),
                    messages: Vec::new(),
                    error: None,
                });
                let core = core.clone();
                return Task::perform(
                    async move {
                        let result = core.list_messages(id.clone()).await.map_err(|error| {
                            format!("No se pudieron cargar los mensajes: {error}")
                        });
                        (id, result)
                    },
                    |(conversation_id, result)| Message::MessagesLoaded {
                        conversation_id,
                        result,
                    },
                );
            }
            Message::MessagesLoaded {
                conversation_id,
                result,
            } => {
                // A load for a conversation that is no longer open is dropped.
                if let Some(chat) = self
                    .chat
                    .as_mut()
                    .filter(|chat| chat.conversation.id == conversation_id)
                {
                    match result {
                        Ok(mut messages) => {
                            messages.sort_by_key(|message| message.sequence);
                            chat.messages = messages;
                        }
                        Err(error) => chat.error = Some(error),
                    }
                }
            }
        }
        Task::none()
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

        let center: Element<'_, Message> = match (&self.error, &self.chat) {
            (Some(error), _) => text(error).into(),
            (None, Some(chat)) => chat_view(chat),
            (None, None) => text("").into(),
        };
        row![
            sidebar,
            rule::vertical(1),
            container(center).padding(12).width(Fill)
        ]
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

    /// The error shown in the window, if any.
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }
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

fn chat_view(chat: &Chat) -> Element<'_, Message> {
    let bold = font::Font {
        weight: font::Weight::Bold,
        ..font::Font::DEFAULT
    };
    let mut header = column![text(&chat.conversation.title).size(20)].spacing(2);
    if let Some(location) = location(&chat.conversation) {
        header = header.push(text(location).size(13));
    }
    let mut messages = column![].spacing(12);
    if let Some(error) = &chat.error {
        messages = messages.push(text(error));
    }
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
    column![
        header,
        rule::horizontal(1),
        scrollable(messages).height(Fill)
    ]
    .spacing(12)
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
