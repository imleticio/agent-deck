//! Talo's native app (HU #13): a sidebar with the projects and conversations of `talo-core`, and
//! the open conversation in the central panel, where you chat with the agent (OpenCode).
//!
//! The app is the usual iced triple, state ([`App`]) + [`Message`] + [`App::update`], plus
//! [`App::view`]. Every effect is a [`Task`] whose output goes back through `update`, so tests
//! drive the app without opening a window.

use std::collections::HashMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

use iced::futures::channel::mpsc;
use iced::futures::{SinkExt, StreamExt};
use iced::keyboard::{self, key};
use iced::widget::text_editor::{self, Binding, KeyPress};
use iced::widget::{button, column, container, row, rule, scrollable, space, text};
use iced::{Center, Element, Fill, Length, Padding, Subscription, Task, font};
use talo_core::Core;
use talo_core::agents::AgentEvent;
use talo_core::models::{
    Conversation, Message as ChatMessage, MessageRole, MessageStatus, Project,
};
use talo_terminal::config::{self as terminal_config, Config as TerminalConfig, Paths};
use talo_terminal::{SessionOptions, TerminalSession, terminal_view};

mod styles;
pub mod theme;

/// Name of the group of conversations without a project ([`Sidebar::unassigned`]). Since HU #15
/// they are listed under `Recent chats` with the others, without a heading.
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
    /// `Recent chats`: every conversation, with a project or not, last updated first
    /// (`updated_at` descending; ties keep the load order, projects first).
    pub fn recent_chats(&self) -> Vec<&Conversation> {
        let mut chats: Vec<&Conversation> = self
            .projects
            .iter()
            .flat_map(|entry| &entry.conversations)
            .chain(&self.unassigned)
            .collect();
        chats.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
        chats
    }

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
    /// A click on a project header (`None`: on `Sin proyecto`).
    SelectProject(Option<String>),
    /// Cmd+N: open the folder picker.
    NewConversation,
    /// The folder picker closed: the chosen folder, or `None` if cancelled.
    FolderPicked(Option<PathBuf>),
    ConversationCreated(Result<Conversation, String>),
    /// Cmd+J: show or hide the terminal panel.
    ToggleTerminal,
    /// An event of a terminal session, routed to it by its id.
    Terminal(talo_terminal::Event),
    /// The sidebar's top button: fold it to its icon column or unfold it.
    ToggleSidebar,
}

/// Title of a conversation created with Cmd+N.
pub const NEW_CONVERSATION: &str = "Nueva conversación";

pub struct App {
    core: Option<Core>,
    sidebar: Sidebar,
    chat: Option<Chat>,
    composer: text_editor::Content,
    /// Conversations with a run in progress, with the text sent (given back if the send fails).
    running: HashMap<String, String>,
    agent_error: Option<String>,
    /// Why the last sidebar load failed; the previous sidebar stays. Cleared by the next load.
    sidebar_error: Option<String>,
    /// The folder picker is open, so Cmd+N does not open another one.
    picking_folder: bool,
    /// One terminal per conversation (by id), started the first time it is shown and kept while
    /// the app runs, also when another conversation is open.
    terminals: HashMap<String, TerminalSession>,
    /// Whether the terminal panel is shown (for every conversation).
    terminal_visible: bool,
    /// Terminal font and colors, loaded when the first terminal starts.
    terminal_config: Option<TerminalConfig>,
    /// Project that receives a new conversation: that of the open conversation or of the last
    /// clicked project header, whichever happened last. `None`: no project.
    selected_project: Option<String>,
    /// Banner for a conversation that could not be created (talo-core's message).
    notice: Option<String>,
    error: Option<String>,
    /// Built once: [`App::theme`] is called on every frame.
    theme: iced::Theme,
    /// Talo's tokens for the widget styles: the palette of `theme`.
    palette: &'static theme::Palette,
    sidebar_expanded: bool,
    /// The startup OpenCode check answered (`AgentStatus`).
    agent_checked: bool,
}

impl App {
    /// Opens the data in `data_dir`, starts loading the sidebar and checks OpenCode. If there is
    /// no data dir or it cannot be opened, the app starts anyway and shows the error.
    ///
    /// OpenCode is checked once, here: the `OpenCode no está disponible` banner stays until the
    /// app restarts, even if OpenCode becomes available meanwhile.
    pub fn new(data_dir: Option<PathBuf>) -> (Self, Task<Message>) {
        Self::start(data_dir, true)
    }

    /// [`App::new`] without the OpenCode check: it never runs `opencode` nor contacts an OpenCode
    /// server at startup. For tests that must not depend on the machine's OpenCode.
    pub fn without_agent_check(data_dir: Option<PathBuf>) -> (Self, Task<Message>) {
        Self::start(data_dir, false)
    }

    fn start(data_dir: Option<PathBuf>, check_agent: bool) -> (Self, Task<Message>) {
        let mut app = Self {
            core: None,
            sidebar: Sidebar::default(),
            chat: None,
            composer: text_editor::Content::new(),
            running: HashMap::new(),
            agent_error: None,
            sidebar_error: None,
            picking_folder: false,
            terminals: HashMap::new(),
            terminal_visible: false,
            terminal_config: None,
            selected_project: None,
            notice: None,
            error: None,
            theme: theme::Mode::default().theme(),
            palette: theme::Mode::default().palette(),
            sidebar_expanded: true,
            agent_checked: false,
        };
        let Some(data_dir) = data_dir else {
            app.error = Some("No se encontró la carpeta de datos del usuario".into());
            return (app, Task::none());
        };
        match Core::initialize(data_dir.clone()) {
            Ok(core) => {
                let sidebar = Task::perform(load_sidebar(core.clone()), Message::SidebarLoaded);
                let task = if check_agent {
                    Task::batch([
                        sidebar,
                        Task::perform(agent_status(core.clone()), Message::AgentStatus),
                    ])
                } else {
                    sidebar
                };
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
            Message::SidebarLoaded(Ok(sidebar)) => {
                self.sidebar = sidebar;
                self.sidebar_error = None;
            }
            // Not fatal: keep the previous sidebar and the open chat.
            Message::SidebarLoaded(Err(error)) => self.sidebar_error = Some(error),
            Message::AgentStatus(error) => {
                self.agent_checked = true;
                self.agent_error = error;
            }
            Message::Open(id) => {
                let Some(conversation) = self.sidebar.conversation(&id) else {
                    return Task::none();
                };
                self.selected_project = conversation.project_id.clone();
                self.chat = Some(Chat {
                    conversation: conversation.clone(),
                    messages: Vec::new(),
                    activity: Vec::new(),
                    error: None,
                });
                // With the panel shown, the conversation's terminal is shown too, not focused
                // (the click that opened it was on the sidebar).
                let terminal = if self.terminal_visible {
                    self.show_terminal(false)
                } else {
                    Task::none()
                };
                return Task::batch([self.load_messages(id), terminal]);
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
                // Esc in a focused terminal belongs to its shell (vim, less, …).
                if self.terminal_focused() {
                    return Task::none();
                }
                let (Some(core), Some(id)) = (&self.core, self.selected()) else {
                    return Task::none();
                };
                if !self.running.contains_key(id) {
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
                let sent = self.running.remove(&conversation_id);
                let Some(chat) = self.open_chat(&conversation_id) else {
                    return Task::none();
                };
                chat.error = error
                    .as_ref()
                    .map(|error| format!("No se pudo enviar el mensaje: {error}"));
                // A failed send gives the text back, unless something else was typed meanwhile.
                if let (Some(_), Some(sent)) = (error, sent)
                    && self.composer.text().trim().is_empty()
                {
                    self.composer = text_editor::Content::with_text(&sent);
                }
                // Show what was saved, not what was streamed.
                return self.load_messages(conversation_id);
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
            Message::SelectProject(project_id) => self.selected_project = project_id,
            Message::NewConversation => {
                if self.core.is_some() && !self.picking_folder {
                    self.picking_folder = true;
                    return Task::perform(
                        async {
                            rfd::AsyncFileDialog::new()
                                .set_title(NEW_CONVERSATION)
                                .pick_folder()
                                .await
                                .map(|folder| folder.path().to_path_buf())
                        },
                        Message::FolderPicked,
                    );
                }
            }
            Message::FolderPicked(None) => self.picking_folder = false,
            Message::FolderPicked(Some(folder)) => {
                self.picking_folder = false;
                let Some(core) = self.core.clone() else {
                    return Task::none();
                };
                self.notice = None;
                let project_id = self.selected_project.clone();
                return Task::perform(
                    async move {
                        core.create_conversation(
                            project_id,
                            NEW_CONVERSATION.to_owned(),
                            Some(folder.to_string_lossy().into_owned()),
                        )
                        .await
                        .map_err(|error| error.to_string())
                    },
                    Message::ConversationCreated,
                );
            }
            Message::ConversationCreated(Ok(conversation)) => {
                let Some(core) = self.core.clone() else {
                    return Task::none();
                };
                // Refresh the sidebar, then open the new conversation from it.
                return Task::perform(load_sidebar(core), Message::SidebarLoaded)
                    .chain(Task::done(Message::Open(conversation.id)));
            }
            Message::ConversationCreated(Err(error)) => self.notice = Some(error),
            Message::ToggleTerminal => {
                if self.chat.is_none() {
                    return Task::none();
                }
                self.terminal_visible = !self.terminal_visible;
                if self.terminal_visible {
                    return self.show_terminal(true);
                }
                for session in self.terminals.values_mut() {
                    session.set_focused(false);
                }
            }
            Message::ToggleSidebar => self.sidebar_expanded = !self.sidebar_expanded,
            Message::Terminal(event) => {
                if let Some(session) = self
                    .terminals
                    .values_mut()
                    .find(|session| session.id() == event.id)
                {
                    return session.update(event).map(Message::Terminal);
                }
            }
        }
        Task::none()
    }

    /// Shows the open conversation's terminal, starting it if it has none or its shell exited:
    /// in the conversation's repo, or `$HOME` without one. Only that terminal may be focused;
    /// `focus` also takes the keyboard from the message field, so keys go to one place.
    fn show_terminal(&mut self, focus: bool) -> Task<Message> {
        let Some(conversation) = self.chat.as_ref().map(|chat| &chat.conversation) else {
            return Task::none();
        };
        let id = conversation.id.clone();
        let mut started = Task::none();
        if self
            .terminals
            .get(&id)
            .is_none_or(TerminalSession::is_closed)
        {
            let config = self
                .terminal_config
                .get_or_insert_with(|| terminal_config::load(&Paths::from_env()))
                .clone();
            let (session, output) = TerminalSession::spawn(SessionOptions {
                cwd: conversation.repository_path.as_ref().map(PathBuf::from),
                config,
                ..SessionOptions::default()
            });
            self.terminals.insert(id.clone(), session);
            started = output.map(Message::Terminal);
        }
        for (conversation_id, session) in &mut self.terminals {
            session.set_focused(focus && *conversation_id == id);
        }
        if focus {
            let unfocus = iced::advanced::widget::operate(
                iced::advanced::widget::operation::focusable::unfocus(),
            );
            return Task::batch([started, unfocus]);
        }
        started
    }

    /// The panel is shown and the open conversation's terminal has the keyboard.
    fn terminal_focused(&self) -> bool {
        self.terminal_visible
            && self
                .selected()
                .and_then(|id| self.terminals.get(id))
                .is_some_and(TerminalSession::is_focused)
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
        self.running.insert(id.clone(), content.clone());
        Task::stream(run_agent(core, id, content))
    }

    /// Window shortcuts ([`shortcut`]) for keys no widget captured; the message field maps its own.
    pub fn subscription(&self) -> Subscription<Message> {
        keyboard::listen().filter_map(shortcut)
    }

    /// The app with the `mode` palette instead of the default (dark).
    pub fn with_theme(mut self, mode: theme::Mode) -> Self {
        self.theme = mode.theme();
        self.palette = mode.palette();
        self
    }

    /// Talo's theme ([`theme::Mode::theme`]): the window background and text colors.
    pub fn theme(&self) -> iced::Theme {
        self.theme.clone()
    }

    pub fn view(&self) -> Element<'_, Message> {
        let p = self.palette;
        let card = container(self.panel_view())
            .style(styles::card(p))
            .width(Fill)
            .height(Fill);
        container(row![
            self.sidebar_view(),
            container(card).padding(Padding {
                top: 8.0,
                right: 12.0,
                bottom: 12.0,
                left: 0.0,
            })
        ])
        .style(styles::shell(p))
        .width(Fill)
        .height(Fill)
        .into()
    }

    /// Talo's `talo-sidebar`, on the window background: the fold button, the sections, then
    /// (unfolded) `Projects` and `Recent chats`, and at the bottom the OpenCode status line and
    /// `Settings`. Folded, it is the column of icons.
    fn sidebar_view(&self) -> Element<'_, Message> {
        let p = self.palette;
        let expanded = self.sidebar_expanded;
        let label = |name| expanded.then_some(name);
        let fold = if expanded {
            Icon::PanelClose
        } else {
            Icon::PanelOpen
        };
        let mut sidebar = column![
            container(nav_button(
                p,
                fold,
                None,
                false,
                Some(Message::ToggleSidebar)
            ))
            .height(40)
            .padding([0, 8])
            .align_y(Center),
            column![
                // Only `Chat` exists in this app: it is the active section.
                nav_button(p, Icon::Chat, label("Chat"), true, None),
                nav_button(p, Icon::Repository, label("Repository"), false, None),
                nav_button(p, Icon::Agents, label("Agents"), false, None),
                nav_button(p, Icon::Projects, label("Projects"), false, None),
            ]
            .spacing(4)
            .padding([0, 8]),
        ];
        sidebar = if expanded {
            sidebar.push(
                scrollable(self.sidebar_details())
                    .style(styles::scrollbar(p))
                    .height(Fill),
            )
        } else {
            sidebar.push(space::vertical())
        };

        let dot = if self.opencode_state() == "ready" {
            styles::EMERALD_400
        } else {
            p.muted_foreground
        };
        let mut status = row![
            container(space())
                .width(6)
                .height(6)
                .style(styles::dot(dot))
        ]
        .spacing(21)
        .align_y(Center);
        if expanded {
            status = status.push(text(self.opencode_label()).size(12));
        }
        let mut bottom = column![];
        if expanded {
            bottom = bottom.push(rule::horizontal(1).style(styles::divider(p.sidebar_border)));
        }
        bottom = bottom
            .push(
                container(status)
                    .height(32)
                    .padding([0, 13])
                    .align_y(Center)
                    .style(styles::tinted(p.muted_foreground)),
            )
            .push(nav_button(
                p,
                Icon::Settings,
                label("Settings"),
                false,
                None,
            ));
        sidebar = sidebar.push(container(bottom).padding(Padding {
            top: 0.0,
            right: 8.0,
            bottom: 8.0,
            left: 8.0,
        }));
        container(sidebar)
            .width(if expanded {
                SIDEBAR_EXPANDED
            } else {
                SIDEBAR_FOLDED
            })
            .height(Fill)
            .into()
    }

    /// The unfolded sidebar's `Projects` and `Recent chats`.
    fn sidebar_details(&self) -> Element<'_, Message> {
        let p = self.palette;
        let heading = |label| {
            text(label)
                .size(12)
                .font(medium())
                .color(p.sidebar_foreground)
        };
        let selected_project = self.selected_project.as_deref();
        let mut projects = column![heading("Projects"), space().height(12)].spacing(2);
        if self.sidebar.projects.is_empty() {
            projects = projects.push(
                container(
                    row![icon(Icon::Folder, 14.0), text("No projects yet").size(12)]
                        .spacing(8)
                        .align_y(Center),
                )
                .padding([0, 2])
                .style(styles::tinted(p.muted_foreground)),
            );
        }
        for entry in &self.sidebar.projects {
            let id = entry.project.id.as_str();
            projects = projects.push(
                button(
                    row![
                        icon(Icon::Folder, 14.0),
                        text(truncate(&entry.project.name, SIDEBAR_TITLE_CHARS)).size(12)
                    ]
                    .spacing(8)
                    .align_y(Center),
                )
                .width(Fill)
                .padding([6, 8])
                .style(styles::list_item(p, selected_project == Some(id)))
                .on_press(project_click(id, selected_project)),
            );
        }
        let mut recent = column![heading("Recent chats"), space().height(8)].spacing(2);
        recent = recent.extend(
            self.sidebar
                .recent_chats()
                .into_iter()
                .map(|conversation| chat_row(p, conversation, self.selected())),
        );
        column![projects, space().height(32), recent]
            .padding(Padding {
                top: 36.0,
                right: 20.0,
                bottom: 4.0,
                left: 20.0,
            })
            .into()
    }

    /// Inside the central card: the banners and the chat, then the terminal panel (Cmd+J).
    fn panel_view(&self) -> Element<'_, Message> {
        let p = self.palette;
        let mut center = column![].spacing(12);
        for banner in [&self.agent_error, &self.sidebar_error, &self.notice]
            .into_iter()
            .flatten()
        {
            center = center.push(banner_view(p, banner));
        }
        center = center.push(match (&self.error, &self.chat) {
            (Some(error), _) => banner_view(p, error),
            (None, Some(chat)) => self.chat_view(chat),
            (None, None) => space().into(),
        });
        let mut panel = column![container(center).padding(24).height(Fill)];
        if let Some(session) = self
            .selected()
            .filter(|_| self.terminal_visible && self.error.is_none())
            .and_then(|id| self.terminals.get(id))
        {
            let mut terminal = column![].spacing(6);
            if session.is_closed() {
                terminal = terminal.push(text(TERMINAL_CLOSED).size(12).color(p.muted_foreground));
            }
            terminal = terminal.push(
                container(terminal_view(session).map(Message::Terminal))
                    .height(280)
                    .width(Fill),
            );
            panel = panel
                .push(rule::horizontal(1).style(styles::divider(p.border)))
                .push(container(terminal).padding([12, 18]));
        }
        panel.into()
    }

    fn chat_view<'a>(&'a self, chat: &'a Chat) -> Element<'a, Message> {
        let p = self.palette;
        let bold = font::Font {
            weight: font::Weight::Bold,
            ..font::Font::DEFAULT
        };
        let mut header = column![text(&chat.conversation.title).size(20)].spacing(2);
        if let Some(location) = location(&chat.conversation) {
            header = header.push(text(location).size(13).color(p.muted_foreground));
        }
        let mut messages = column![].spacing(12);
        for message in &chat.messages {
            let mut author = row![text(role_label(message.role)).font(bold)].spacing(8);
            if let Some(label) = status_label(message.status) {
                author = author.push(text(label).size(12).color(p.muted_foreground));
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
                .map(|line| Element::from(text(line).size(12).color(p.muted_foreground))),
        );
        if let Some(error) = &chat.error {
            messages = messages.push(banner_view(p, error));
        }

        let mut composer = iced::widget::text_editor(&self.composer)
            .placeholder("Escribe un mensaje…")
            .height(80)
            .padding(12)
            .style(styles::composer(p))
            .key_binding(composer_binding);
        if self.composer_enabled() {
            composer = composer.on_action(Message::Edit);
        }
        let action = if self.is_running() {
            button("Detener").on_press(Message::Stop)
        } else {
            button("Enviar").on_press_maybe(self.can_send().then_some(Message::Send))
        };
        column![
            header,
            rule::horizontal(1).style(styles::divider(p.border)),
            scrollable(messages)
                .style(styles::scrollbar(p))
                .height(Fill),
            row![composer, action.padding([8, 14]).style(styles::primary(p))]
                .spacing(8)
                .align_y(Center)
        ]
        .spacing(12)
        .into()
    }

    /// Project that receives a conversation created with Cmd+N (`None`: no project).
    pub fn selected_project(&self) -> Option<&str> {
        self.selected_project.as_deref()
    }

    /// Banner with talo-core's error when a new conversation could not be created.
    pub fn notice(&self) -> Option<&str> {
        self.notice.as_deref()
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

    /// Whether the message field takes input: a conversation is open and OpenCode is available.
    /// It stays enabled while a run is in progress, so Esc in the field reaches `Stop` (an iced
    /// `text_editor` without `on_action` ignores every key) and the next message can be typed;
    /// [`can_send`](Self::can_send) still blocks sending it.
    pub fn composer_enabled(&self) -> bool {
        self.core.is_some() && self.agent_error.is_none() && self.chat.is_some()
    }

    /// Why the last sidebar reload failed, shown as a banner until the next successful load.
    pub fn sidebar_error(&self) -> Option<&str> {
        self.sidebar_error.as_deref()
    }

    /// Whether the terminal panel is shown.
    pub fn terminal_visible(&self) -> bool {
        self.terminal_visible
    }

    /// The terminal session of a conversation, if it was ever shown.
    pub fn terminal(&self, conversation_id: &str) -> Option<&TerminalSession> {
        self.terminals.get(conversation_id)
    }

    /// Text of the message field.
    pub fn composer_text(&self) -> String {
        self.composer.text()
    }

    /// Whether the open conversation has a run in progress.
    pub fn is_running(&self) -> bool {
        self.selected()
            .is_some_and(|id| self.running.contains_key(id))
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

    /// Whether the sidebar is unfolded (the default) or folded to its icon column.
    pub fn sidebar_expanded(&self) -> bool {
        self.sidebar_expanded
    }

    /// The sidebar's status line, `OpenCode · <estado>`: `checking` until the startup check
    /// answers, then `ready`, or `error` when the `OpenCode no está disponible` banner shows.
    pub fn opencode_label(&self) -> String {
        format!("OpenCode · {}", self.opencode_state())
    }

    fn opencode_state(&self) -> &'static str {
        match (self.agent_checked, &self.agent_error) {
            (false, _) => "checking",
            (true, None) => "ready",
            (true, Some(_)) => "error",
        }
    }

    /// The error shown in the window, if any.
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }
}

/// Shown above a terminal whose shell exited.
pub const TERMINAL_CLOSED: &str = "La terminal terminó. Cmd+J dos veces abre otra.";

/// Window shortcuts: Cmd+N opens the folder picker and Cmd+J shows or hides the terminal (not
/// on key repeat); Esc stops the run.
pub fn shortcut(event: keyboard::Event) -> Option<Message> {
    let keyboard::Event::KeyPressed {
        key,
        physical_key,
        modifiers,
        repeat,
        ..
    } = event
    else {
        return None;
    };
    if !repeat && let Some(message) = command_shortcut(&key, physical_key, modifiers) {
        return Some(message);
    }
    matches!(key, keyboard::Key::Named(key::Named::Escape)).then_some(Message::Stop)
}

/// Plain Cmd+N and Cmd+J (no Shift, Alt or Ctrl), by the key's latin letter so they work on any
/// keyboard layout (as iced does for Cmd+C).
fn command_shortcut(
    key: &keyboard::Key,
    physical_key: key::Physical,
    modifiers: keyboard::Modifiers,
) -> Option<Message> {
    if modifiers != keyboard::Modifiers::COMMAND {
        return None;
    }
    match key.to_latin(physical_key)? {
        'n' => Some(Message::NewConversation),
        'j' => Some(Message::ToggleTerminal),
        _ => None,
    }
}

/// Key bindings of the message field: Enter sends, Shift+Enter breaks the line (the default
/// binding), Esc stops the run, Cmd+N opens the folder picker, Cmd+J the terminal.
pub fn composer_binding(press: KeyPress) -> Option<Binding<Message>> {
    if matches!(press.status, text_editor::Status::Focused { .. }) {
        if let Some(message) = command_shortcut(&press.key, press.physical_key, press.modifiers) {
            return Some(Binding::Custom(message));
        }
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

/// Width of the unfolded sidebar (Talo's `.talo-sidebar-slot[data-expanded]`: 14rem) and of the
/// folded icon column (48 px).
const SIDEBAR_EXPANDED: f32 = 224.0;
const SIDEBAR_FOLDED: f32 = 48.0;

/// Characters of a sidebar title (project, conversation, branch) before it is cut with `…`.
pub const SIDEBAR_TITLE_CHARS: usize = 20;

/// `text` cut to `max_chars` characters (not bytes), the last one `…`; unchanged if it fits.
/// iced 0.14 text has no ellipsis, so the sidebar cuts by characters.
pub fn truncate(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_owned();
    }
    let kept: String = text.chars().take(max_chars.saturating_sub(1)).collect();
    format!("{}…", kept.trim_end())
}

/// The message of a click on a project row: it selects that project for Cmd+N, or no project
/// when it was already selected (#13's `Sin proyecto` header is gone).
pub fn project_click(project_id: &str, selected_project: Option<&str>) -> Message {
    Message::SelectProject((selected_project != Some(project_id)).then(|| project_id.to_owned()))
}

fn medium() -> font::Font {
    font::Font {
        weight: font::Weight::Medium,
        ..font::Font::DEFAULT
    }
}

#[derive(Debug, Clone, Copy)]
enum Icon {
    PanelClose,
    PanelOpen,
    Chat,
    Repository,
    Agents,
    Projects,
    Folder,
    Branch,
    Settings,
}

/// The one place icons are drawn, in the text color of their button or container. Placeholder
/// glyphs for now; HU #15 T4 draws Talo's Lucide SVGs here.
fn icon<'a>(kind: Icon, size: f32) -> Element<'a, Message> {
    let glyph = match kind {
        Icon::PanelClose => "⇤",
        Icon::PanelOpen => "⇥",
        Icon::Chat => "▢",
        Icon::Repository => "⑂",
        Icon::Agents => "◎",
        Icon::Projects => "▦",
        Icon::Folder => "▭",
        Icon::Branch => "⑂",
        Icon::Settings => "⚙",
    };
    text(glyph).size(size).width(size).align_x(Center).into()
}

/// A sidebar section, the fold button or `Settings`: 32 pt high, icon then label; without a
/// label (folded sidebar, fold button) a 32 pt square.
fn nav_button<'a>(
    p: &'static theme::Palette,
    kind: Icon,
    label: Option<&'a str>,
    active: bool,
    on_press: Option<Message>,
) -> Element<'a, Message> {
    let mut content = row![icon(kind, 14.0)]
        .spacing(18)
        .height(Fill)
        .align_y(Center);
    if let Some(label) = label {
        content = content.push(text(label).size(13).font(medium()));
    }
    button(content)
        .height(32)
        .width(if label.is_some() {
            Length::Fill
        } else {
            Length::Fixed(32.0)
        })
        .padding([0, 9])
        .style(styles::nav_item(p, active))
        .on_press_maybe(on_press)
        .into()
}

/// A `Recent chats` row: icon and title, and the branch below when it has one; a click opens it.
fn chat_row<'a>(
    p: &'static theme::Palette,
    conversation: &'a Conversation,
    selected: Option<&str>,
) -> Element<'a, Message> {
    let active = selected == Some(conversation.id.as_str());
    let title = text(truncate(&conversation.title, SIDEBAR_TITLE_CHARS)).size(12);
    let title = if active { title.font(medium()) } else { title };
    let mut content = column![
        row![icon(Icon::Chat, 14.0), title]
            .spacing(8)
            .align_y(Center)
    ]
    .spacing(2);
    if let Some(branch) = &conversation.branch {
        content = content.push(
            container(
                row![
                    icon(Icon::Branch, 14.0),
                    text(truncate(branch, SIDEBAR_TITLE_CHARS)).size(11)
                ]
                .spacing(8)
                .align_y(Center),
            )
            .style(styles::tinted(styles::faded(p.muted_foreground, 0.75))),
        );
    }
    button(content)
        .width(Fill)
        .padding(8)
        .style(styles::list_item(p, active))
        .on_press(Message::Open(conversation.id.clone()))
        .into()
}

/// An error or notice in the central card.
fn banner_view<'a>(p: &'static theme::Palette, message: &'a str) -> Element<'a, Message> {
    container(text(message).size(13))
        .padding([10, 14])
        .width(Fill)
        .style(styles::banner(p))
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
