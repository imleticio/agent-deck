//! Talo's native app (HU #13): a sidebar with the projects and conversations of `talo-core`.
//!
//! The app is the usual iced triple, state ([`App`]) + [`Message`] + [`App::update`], plus
//! [`App::view`]. Every effect is a [`Task`] whose output goes back through `update`, so tests
//! drive the app without opening a window.

use std::ffi::OsString;
use std::path::PathBuf;

use iced::widget::{column, container, row, rule, scrollable, text};
use iced::{Element, Fill, Task};
use talo_core::Core;
use talo_core::models::{Conversation, Project};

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

#[derive(Debug, Clone)]
pub enum Message {
    SidebarLoaded(Result<Sidebar, String>),
}

pub struct App {
    core: Option<Core>,
    sidebar: Sidebar,
    error: Option<String>,
}

impl App {
    /// Opens the data in `data_dir` and starts loading the sidebar. If there is no data dir or
    /// it cannot be opened, the app starts anyway and shows the error.
    pub fn new(data_dir: Option<PathBuf>) -> (Self, Task<Message>) {
        let mut app = Self {
            core: None,
            sidebar: Sidebar::default(),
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
        }
        Task::none()
    }

    pub fn view(&self) -> Element<'_, Message> {
        let mut list = column![].spacing(4);
        for entry in &self.sidebar.projects {
            list = list.push(text(&entry.project.name).size(15));
            list = list.extend(entry.conversations.iter().map(conversation_item));
        }
        list = list.push(text(UNASSIGNED).size(15));
        list = list.extend(self.sidebar.unassigned.iter().map(conversation_item));
        let sidebar = container(scrollable(list.padding(12)))
            .width(260)
            .height(Fill);

        let center: Element<'_, Message> = match &self.error {
            Some(error) => text(error).into(),
            None => text("").into(),
        };
        row![sidebar, rule::vertical(1), container(center).padding(12).width(Fill)].into()
    }

    pub fn sidebar(&self) -> &Sidebar {
        &self.sidebar
    }

    /// The error shown in the window, if any.
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }
}

fn conversation_item(conversation: &Conversation) -> Element<'_, Message> {
    container(text(&conversation.title).size(13))
        .padding([0, 12])
        .into()
}

/// Loads the projects (`list_projects`), the conversations of each one
/// (`list_conversations(Some(id))`) and the conversations without a project.
pub async fn load_sidebar(core: Core) -> Result<Sidebar, String> {
    let error = |error: talo_core::errors::AppError| format!("No se pudo cargar la sidebar: {error}");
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
