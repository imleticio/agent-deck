//! Talo's native app (HU #13): a sidebar with the projects and conversations of `talo-core`, and
//! the open conversation in the central panel, where you chat with the agent (Claude Code by default).
//!
//! The app is the usual iced triple, state ([`App`]) + [`Message`] + [`App::update`], plus
//! [`App::view`]. Every effect is a [`Task`] whose output goes back through `update`, so tests
//! drive the app without opening a window.

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::pin::pin;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use iced::futures::channel::mpsc;
use iced::futures::future::{Either, select};
use iced::futures::{SinkExt, Stream, StreamExt};
use iced::keyboard::{self, key};
use iced::widget::text::LineHeight;
use iced::widget::text_editor::{self, Binding, KeyPress};
use iced::widget::{
    button, column, container, markdown, rich_text, row, rule, scrollable, space, text,
};
use iced::{Center, Element, Fill, Length, Padding, Pixels, Subscription, Task, border, font};
use talo_core::Core;
use talo_core::agents::{AgentEvent, AgentModelChoice, PermissionLevel, PromptContext};
use talo_core::errors::AppError;
use talo_core::models::{
    Conversation, Message as ChatMessage, MessageRole, MessageStatus, NewConversation, Project,
};
use talo_core::services::agent::{AgentNotification, STOP_LIMIT};
use talo_core::services::images::Image;
use talo_core::services::turns::ThreadSnapshot;
use talo_terminal::config::{self as terminal_config, Config as TerminalConfig, Paths};
use talo_terminal::{SessionOptions, TerminalSession, terminal_view};

pub mod activity;
pub mod attachments;
pub mod viewer;
pub mod background;
pub mod by_project;
pub mod failed_copy;
pub mod choices;
pub mod code_view;
mod effort_bar;
pub mod file_icons;
mod field_keys;
pub mod fonts;
pub mod close_dialog;
pub mod delete_dialog;
pub mod details;
mod give_way;
pub mod glass;
pub mod haze;
pub mod icons;
pub mod instance;
mod live;
pub mod menu;
mod motion;
mod occlusion;
pub mod organize;
pub mod popover;
pub mod paste_dialog;
mod pasteboard;
mod plain_svg;
pub mod project_tile;
pub mod projects;
pub mod reading;
pub mod rename;
pub mod ring;
pub mod requests;
pub mod startup;
mod quit;
pub mod side_panel;
pub mod sidebar;
mod split;
pub mod styles;
mod tail;
pub mod title_bar;
pub mod web_view;

use icons::{Icon, icon};
use reading::{CopyKey, block_code, copy_button};
pub use requests::Approval;
pub mod theme;
pub mod thread_menu;

/// The window's title.
pub const TITLE: &str = "Talo";

/// Data directory: `AGENT_DECK_DATA_DIR` when set (pass its `std::env::var_os`), else talo-core's
/// [`default_data_dir`](talo_core::default_data_dir), agent-deck's own.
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
    /// Every conversation, with a project or not, last updated first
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

    fn conversations_mut(&mut self) -> impl Iterator<Item = &mut Conversation> {
        self.projects
            .iter_mut()
            .flat_map(|entry| &mut entry.conversations)
            .chain(&mut self.unassigned)
    }

    fn conversation(&self, id: &str) -> Option<&Conversation> {
        self.projects
            .iter()
            .flat_map(|entry| &entry.conversations)
            .chain(&self.unassigned)
            .find(|conversation| conversation.id == id)
    }
}

/// A conversation as the central panel shows it. One that is not open is kept while it runs or has
/// an error to show.
#[derive(Debug, Clone)]
pub struct Chat {
    pub conversation: Conversation,
    /// Ordered by `sequence`.
    pub messages: Vec<ChatMessage>,
    /// What the agent did in its turns (HU #30).
    work: activity::Work,
    /// Why the messages could not be loaded or sent. Of one that was sent, it stays until the next.
    pub error: Option<String>,
    /// The parsed markdown of each message, by index (see [`Chat::body`]).
    markdown: Vec<Parsed>,
    /// The images of each message with some, by `sequence` (HU #48).
    pictures: HashMap<i64, Vec<attachments::Picture>>,
    live: live::Live,
}

/// A message's markdown as last parsed, and how many bytes of its content that parse covers.
#[derive(Debug, Clone, Default)]
struct Parsed {
    items: Vec<markdown::Item>,
    source_len: usize,
}

/// What [`App::view`] draws for one message.
#[derive(Debug)]
pub enum Body<'a> {
    /// My message: plain text in a bubble.
    Bubble(&'a str),
    /// A reply as markdown (while it streams, as last parsed).
    Markdown(&'a [markdown::Item]),
    /// A reply with no parsed markdown (the cache and the message list disagree): its text as
    /// it is, rather than nothing.
    Plain(&'a str),
}

/// A streaming reply is parsed again once this many bytes arrived since the last parse; the rest
/// waits for the next [`Message::FlushMarkdown`] tick ([`MARKDOWN_FLUSH`]) or the end of the run.
pub const REPARSE_BYTES: usize = 256;

/// How long the app waits, once its agents are stopped, to hear that every message is saved.
const LAST_WORDS: Duration = Duration::from_secs(3);

/// How long the agent's check goes on before the sidebar says so.
const AGENT_SLOW: Duration = Duration::from_secs(3);

/// How often [`App::subscription`] flushes a reply's unparsed tail while there is one.
pub const MARKDOWN_FLUSH: Duration = Duration::from_millis(50);

impl Chat {
    /// The markdown items of message `index`, as drawn: a reply (and any [`MessageLayout::Prose`]
    /// message) is parsed; my messages are bubbles of plain text, so they have none.
    pub fn markdown(&self, index: usize) -> &[markdown::Item] {
        self.markdown
            .get(index)
            .map_or(&[], |parsed| parsed.items.as_slice())
    }

    /// How many bytes of message `index` its drawn markdown covers (`None`: not parsed).
    pub fn markdown_len(&self, index: usize) -> Option<usize> {
        self.markdown.get(index).map(|parsed| parsed.source_len)
    }

    /// Adds my message and the empty reply, at once; storage replaces them when the run ends.
    fn post(&mut self, content: &str, pictures: Vec<attachments::Picture>) {
        let next = self.messages.last().map_or(1, |message| message.sequence + 1);
        // One that failed may have left its own there.
        self.pictures.insert(next, pictures);
        let mine = (0, MessageRole::User, content, MessageStatus::Completed);
        let reply = (1, MessageRole::Assistant, "", MessageStatus::Streaming);
        for (offset, role, content, status) in [mine, reply] {
            self.messages.push(ChatMessage {
                id: String::new(),
                conversation_id: self.conversation.id.clone(),
                sequence: next + offset,
                role,
                content: content.to_owned(),
                status,
                model_id: None,
                created_at: String::new(),
                updated_at: String::new(),
            });
        }
        self.parse_markdown();
        self.sent();
    }

    /// What is drawn for message `index`.
    pub fn body(&self, index: usize) -> Body<'_> {
        let Some(message) = self.messages.get(index) else {
            return Body::Plain("");
        };
        match (message_layout(message.role), self.markdown.get(index)) {
            (MessageLayout::Bubble, _) => Body::Bubble(&message.content),
            (MessageLayout::Prose, Some(parsed)) => Body::Markdown(&parsed.items),
            (MessageLayout::Prose, None) => Body::Plain(&message.content),
        }
    }

    fn parse_markdown(&mut self) {
        self.work.parse();
        let parse = |message| parse_reply(&self.work, message);
        self.markdown = self.messages.iter().map(parse).collect();
    }

    /// Bytes of the last message not in its parsed markdown yet (a streaming reply's tail).
    fn pending(&self) -> usize {
        match (self.messages.last(), self.markdown.last()) {
            (Some(message), Some(parsed)) => {
                message.content.len().saturating_sub(parsed.source_len)
            }
            _ => 0,
        }
    }

    /// Parses the last message again, whole: a streaming reply only grows at the end. Throttled
    /// by [`REPARSE_BYTES`] and [`MARKDOWN_FLUSH`], so a reply of `n` bytes costs about
    /// `n / 256` parses plus one per tick, not one per delta.
    fn parse_last(&mut self) {
        if let (Some(message), Some(parsed)) = (self.messages.last(), self.markdown.last_mut()) {
            self.work.parse_last();
            *parsed = parse_reply(&self.work, message);
        }
    }
}

/// A chat not saved yet (HU #18): a question over the message field. Nothing is stored
/// until its first message is sent, which creates the conversation ([`conversation_title`]).
/// There is one, kept with its unsent text while a conversation is open.
#[derive(Debug, Clone, Default)]
pub struct Draft {
    /// The repo picked in its repository control, or suggested; `None`: `Choose repository`.
    pub repository: Option<DraftRepository>,
    /// The user picked or removed the repo, so it is not suggested any more.
    chosen: bool,
    /// The model picked in it; `None`: the last one chosen for a thread.
    model: Option<Option<AgentModelChoice>>,
    /// The permission level picked in it; `None`: the default one of Settings.
    permission: Option<PermissionLevel>,
}

/// A git repo as talo-core resolves it: its root and its branch (or short revision, detached).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DraftRepository {
    pub path: String,
    pub branch: String,
}

impl DraftRepository {
    /// Its folder's name.
    fn name(&self) -> &str {
        folder_name(&self.path)
    }

    /// Of a project just proposed it is not known yet.
    fn branch(&self) -> Option<&str> {
        Some(self.branch.as_str()).filter(|branch| !branch.is_empty())
    }
}

/// The last part of `path`.
fn folder_name(path: &str) -> &str {
    Path::new(path)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or(path)
}

impl From<talo_core::git::Repository> for DraftRepository {
    fn from(repository: talo_core::git::Repository) -> Self {
        Self {
            path: repository.path,
            branch: repository.branch.unwrap_or(repository.revision),
        }
    }
}

/// As [`parse_markdown`]; the texts of a reply with rows between them are parsed there, one by one.
fn parse_reply(work: &activity::Work, message: &ChatMessage) -> Parsed {
    if work.rows_of(&message.id).is_none() {
        return parse_markdown(message);
    }
    Parsed {
        items: Vec::new(),
        source_len: message.content.len(),
    }
}

fn parse_markdown(message: &ChatMessage) -> Parsed {
    Parsed {
        items: match message_layout(message.role) {
            MessageLayout::Bubble => Vec::new(),
            MessageLayout::Prose => markdown::parse(&message.content).collect(),
        },
        source_len: message.content.len(),
    }
}

#[derive(Debug, Clone)]
pub enum Message {
    SidebarLoaded(Result<Sidebar, String>),
    /// Result of the startup `agents().status()` check: the banner text, if the agent is
    /// not available.
    AgentStatus(Option<String>),
    /// It takes long to answer.
    AgentSlow,
    /// A click on a sidebar conversation (its id).
    Open(String),
    MessagesLoaded {
        conversation_id: String,
        result: Result<ThreadSnapshot, String>,
    },
    /// An action in the message field.
    Edit(text_editor::Action),
    /// About the images of a message (HU #48).
    Attach(attachments::Event),
    /// About the image seen large.
    Viewer(viewer::Event),
    /// Enter or the send button.
    Send,
    /// The stop button: stops the reply of the open conversation.
    Stop,
    /// Esc, unless a focused terminal takes it: cancels a close, a deletion or a paste that asks,
    /// or the new title of the thread, else stops the reply if the message field is empty.
    Escape,
    /// An event from the `send_with_context` callback, of any conversation.
    Agent(AgentNotification),
    /// `Approve` or `Decline` in an approval card.
    Respond {
        conversation_id: String,
        request_id: String,
        allow: bool,
    },
    /// In the card of a question (HU #31).
    Question(requests::Event),
    /// talo-core took the answer; the error, if it could not.
    Responded {
        conversation_id: String,
        request_id: String,
        error: Option<String>,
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
    /// A click on a project header (`None`: without a project).
    SelectProject(Option<String>),
    /// The `New thread` row, or Cmd+N: open the [`Draft`].
    NewConversation,
    /// A click on the draft's repository control: open the folder picker.
    PickRepository,
    /// The `×` next to the draft's repository: no repo.
    ClearRepository,
    /// The folder picker closed: the chosen folder, or `None` if cancelled.
    FolderPicked(Option<PathBuf>),
    /// talo-core resolved the picked folder: the repo, or why it is not one.
    RepositoryResolved(Result<DraftRepository, String>),
    /// The last used repo still is one, with its branch now: suggest it in an untouched draft.
    RepositorySuggested(DraftRepository),
    /// The draft's first send created its conversation (or failed to).
    ConversationCreated(Result<Conversation, String>),
    /// Cmd+J: show or hide the terminal panel.
    ToggleTerminal,
    /// An event of a terminal session, routed to it by its id.
    Terminal(talo_terminal::Event),
    /// Cmd+B or the top bar's button: hide the sidebar, or show it with its last width.
    ToggleSidebar,
    /// The mouse was pressed on the sidebar's edge.
    SidebarGrabbed,
    /// The grabbed edge moved to this x of the window.
    SidebarDragged(f32),
    /// The grabbed edge was released: its width is kept, or under 208 px the sidebar is hidden.
    SidebarReleased,
    /// The window's size (at opening and when it changes).
    WindowResized(iced::window::Id, iced::Size),
    /// The top bar was pressed: the window follows the mouse.
    DragWindow,
    /// A double click on the top bar, as on a macOS title bar.
    ZoomWindow,
    /// The window opened: with glass, the effect view goes behind it.
    WindowOpened(iced::window::Id),
    /// [`glass::install`] returned: on an error the app falls back to the solid sidebar.
    GlassInstalled(Result<(), String>),
    /// A click on a link in a reply: opens it in the browser if it is a web address.
    Link(markdown::Uri),
    /// A click on a row of the agent's work (HU #30).
    Activity(activity::Event),
    /// Scrolling, copying and links that could not be opened (HU #35).
    Reading(reading::Event),
    /// Parse the streaming reply's tail now (a [`MARKDOWN_FLUSH`] tick).
    FlushMarkdown,
    /// The sidebar's `Settings`: show the Settings screen in place of the chat.
    OpenSettings,
    /// `Settings` again: back to the open chat (or draft).
    CloseSettings,
    /// Cmd+, or `Settings…` in the menu: what the sidebar's `Settings` does now.
    ToggleSettings,
    /// Settings' `Choose image`: open the file picker (images only).
    PickBackground,
    /// The file picker closed: the chosen image, or `None` if cancelled.
    BackgroundPicked(Option<PathBuf>),
    /// The picked image was decoded and copied into `<data_dir>/backgrounds/` (its stored
    /// path), or the `Could not load the background image: <error>` message.
    BackgroundSaved(Result<String, String>),
    /// Settings' `Remove image`: no background.
    RemoveBackground,
    /// Settings' `Haze background` switch.
    HazeBackground(bool),
    /// Settings' `Translucent window` switch: saved for the next start.
    TranslucentWindow(bool),
    /// Settings' `Show in thread` select.
    BackgroundScope(background::Scope),
    /// `Default permission level`.
    DefaultPermission(PermissionLevel),
    /// Settings' `Empty thread intensity` slider (an opacity, 0 to [`background::MAX_OPACITY`]).
    EmptyOpacity(u8),
    /// Settings' `Conversation intensity` slider.
    SessionOpacity(u8),
    /// Settings' `Show conversation` / `Show empty chat` button over the preview.
    TogglePreview,
    /// A Settings slider was released: write the preference (not on every tick).
    OpacityReleased,
    /// A write of `preferences.json` ended (`false`: it failed).
    PreferenceSaved(bool),
    /// The haze layer of the chat side of the window got this logical size.
    CardResized(iced::Size),
    /// The haze layer of the Settings preview got this logical size.
    PreviewResized(iced::Size),
    /// The window's scale factor (at opening and when it changes).
    ScaleFactor(f32),
    /// The sidebar's glow layer got this logical size.
    SidebarResized(iced::Size),
    /// The window's close button: asks if agents are running, else writes what is pending and
    /// exits.
    CloseRequested(iced::window::Id),
    /// Cmd+Q, `Quit` or another way to quit: like the close button.
    QuitRequested,
    /// `Cancel` in the question before closing.
    CancelClose,
    /// `Stop and Close` in it.
    StopAndClose,
    /// `Save and Close` in the one about the files with changes.
    SaveAndClose,
    /// `Close Without Saving` in it.
    CloseUnsaved,
    /// A second passed while agents run ([`App::ticks`]).
    Tick(SystemTime),
    /// The window got the focus, or lost it.
    WindowFocused(bool),
    /// The `Working` heading: fold or unfold it.
    ToggleWorking,
    /// Settling and pinning threads (HU #36).
    Organize(organize::Event),
    /// Renaming the open thread (HU #36).
    Rename(rename::Event),
    /// The menu of the open thread.
    ThreadMenu(thread_menu::Event),
    /// Deleting it (HU #36).
    Delete(delete_dialog::Event),
    /// Choosing the model and its effort (HU #33).
    Choices(choices::Event),
    /// Projects and their folders (HU #38).
    Projects(projects::Event),
    /// The threads by project and worktree (HU #7).
    ByProject(by_project::Event),
    /// The tabs, the launcher and the width of the side panel.
    SidePanel(side_panel::Event),
    /// Another shell in the place of one that ended there.
    RestartTerminal(side_panel::TabId),
    Browser(side_panel::browser::Event),
    Diff(side_panel::diff::Event),
    Files(side_panel::files::Event),
    Links(side_panel::links::Event),
    PullRequest(side_panel::pull_request::Event),
    SideChat(side_panel::side_chat::Event),
    /// The card with the details of the thread.
    Details(details::Event),
    /// A result that was seen is stored (or could not be).
    SeenStored,
    /// No agent is left running.
    AgentsStopped,
    /// The end of some reply was not heard of in [`LAST_WORDS`]: exit without it.
    WaitedEnough,
    /// The background image was decoded for the haze (or why it could not be).
    HazeSource {
        path: String,
        result: Result<Arc<image::RgbImage>, String>,
    },
    /// The debounce of a haze ended: render it if it is still wanted.
    HazeDue(haze::Key),
    /// A haze was rendered off the UI thread (`None`: the render panicked; it is not retried).
    HazeRendered(haze::Key, Option<iced::widget::image::Handle>),
    /// The first copy of Talo's data, or a second process ([`startup`]).
    Startup(startup::Message),
}

/// What the chat side of the window shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Screen {
    /// The open conversation or the draft.
    #[default]
    Chat,
    /// Settings, with the chat background section (HU #20).
    Settings,
}

/// The sidebar row that opens a draft, and the title of a draft whose first line is empty.
pub const NEW_THREAD: &str = "New thread";

/// The draft's repository control without a repo.
pub const CHOOSE_REPOSITORY: &str = "Choose repository";

/// What an empty thread asks; with a repo, `… in <its folder>?`.
const QUESTION: &str = "What do you want to work on";

/// A message field with its round button, of the open thread or of the conversation beside it.
struct Field<'a> {
    content: &'a text_editor::Content,
    /// Those of the field, its card, its place in it, and the button.
    ids: [&'static str; 4],
    placeholder: &'static str,
    lines: f32,
    haze: bool,
    enabled: bool,
    action: ComposerAction,
    /// Its first message waits for its conversation.
    creating: bool,
    /// When the last message was sent.
    sent: Option<Instant>,
    /// Whether pasting images attaches them.
    attaches: bool,
    /// What goes over the field.
    above: Option<Element<'a, Message>>,
    /// What goes before the button, at the start and at the end of its line.
    controls: [Option<Element<'a, Message>>; 2],
}

/// The id of the message field.
const FIELD: &str = "message-field";

/// What the empty message field shows.
pub const PLACEHOLDER: &str = "Ask anything…";

/// Characters of a title taken from the first message (Talo's `conversationTitle`).
pub const TITLE_CHARS: usize = 72;

/// The title of a conversation created by its first message: the first line, trimmed, cut to
/// [`TITLE_CHARS`] characters; [`NEW_THREAD`] if that is empty.
pub fn conversation_title(text: &str) -> String {
    let title: String = text
        .split('\n')
        .next()
        .unwrap_or_default()
        .trim()
        .chars()
        .take(TITLE_CHARS)
        .collect();
    if title.is_empty() {
        NEW_THREAD.to_owned()
    } else {
        title
    }
}

/// A run in progress.
struct Run {
    /// What was sent, given back if the send fails.
    sent: attachments::Outgoing,
    started: SystemTime,
    /// The id of its reply, once the agent starts.
    reply: Option<String>,
}

pub struct App {
    core: Option<Core>,
    sidebar: Sidebar,
    chat: Option<Chat>,
    /// The conversations not open that run or have an error to show, by id.
    background: HashMap<String, Chat>,
    /// The draft, shown when no conversation is open (at startup and after `New thread`).
    draft: Option<Draft>,
    /// The draft's first message while its conversation is created (given back if it fails).
    creating: Option<attachments::Outgoing>,
    /// The message field of what is open: a conversation or the draft.
    composer: text_editor::Content,
    /// Where the message field of a new thread is.
    field_place: motion::Place,
    /// The unsent text of what is not open, by conversation id (`None`: the draft). No entry:
    /// nothing typed. Kept while the app runs.
    unsent: HashMap<Option<String>, text_editor::Content>,
    /// The images not sent, of what is open and of the rest.
    attachments: attachments::Attachments,
    /// The image seen large.
    viewer: Option<viewer::Viewer>,
    /// How many loads of its messages each conversation has in flight; none is sent meanwhile,
    /// since a late load would replace the message and its streaming reply.
    loading: HashMap<String, usize>,
    /// Conversations with a run in progress.
    running: HashMap<String, Run>,
    /// The folder of the threads without a repo, without links, as their agents say it.
    scratch: Option<PathBuf>,
    /// The time of the last [`Message::Tick`] or start of a run, for the times on screen. Without
    /// runs, that of the last message.
    now: SystemTime,
    /// When the last request was answered (see [`ANSWER_PAUSE`]).
    answered: Option<Instant>,
    agent_error: Option<String>,
    /// Why the last sidebar load failed; the previous sidebar stays. Cleared by the next load.
    sidebar_error: Option<String>,
    /// The folder picker is open, so the repository control does not open another one.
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
    /// Banner for a folder that is not a repo (talo-core's message) or a conversation that
    /// could not be created.
    notice: Option<String>,
    error: Option<String>,
    /// Talo's data could not be copied: its screen takes the window until it is answered.
    failed_copy: Option<failed_copy::FailedCopy>,
    /// Whether opening the data after a failed copy checks the agent, as at startup.
    check_agent: bool,
    /// Built once: [`App::theme`] is called on every frame.
    theme: iced::Theme,
    /// Talo's tokens for the widget styles: the palette of `theme`.
    palette: &'static theme::Palette,
    /// The sidebar's edge is grabbed; its x once it moved. The width in use while it lasts.
    sidebar_drag: Option<Option<f32>>,
    window_id: Option<iced::window::Id>,
    window_size: iced::Size,
    /// The startup agent check answered (`AgentStatus`).
    agent_checked: bool,
    /// It takes long to answer.
    agent_slow: bool,
    /// What is behind the content: the macOS glass or the solid sidebar color.
    backdrop: glass::Backdrop,
    /// What the chat side shows: the chat or Settings.
    screen: Screen,
    /// The chat background preference, as in `<data_dir>/preferences.json`.
    chat_background: background::Preference,
    /// The saved image was not found at startup: no background until another is chosen.
    background_missing: bool,
    /// The file picker is open or the picked image is being loaded (`Adding image…`).
    background_busy: bool,
    /// Settings' message: missing image, unreadable image, or the preference not saved.
    settings_error: Option<String>,
    /// The Settings preview shows a conversation instead of an empty chat.
    preview_conversation: bool,
    /// Writes `preferences.json` ([`background::save`]; injected by tests).
    preference_writer: background::Writer,
    /// A write is running; `save_again`: the preference changed meanwhile, write it once more.
    saving: bool,
    save_again: bool,
    /// The palette mode (the haze's transcript gradient differs in light).
    mode: theme::Mode,
    /// The window's scale factor, once known.
    scale_factor: Option<f32>,
    /// Logical sizes of the card's and the preview's haze layers, as their sensors report them.
    card_size: Option<iced::Size>,
    preview_size: Option<iced::Size>,
    sidebar_size: Option<iced::Size>,
    /// Slider ticks not written yet (the slider was not released).
    unsaved: bool,
    /// The question before closing with agents running, or their end.
    close: Option<close_dialog::Step>,
    /// It closes without the changes of the files that are not saved.
    leaves_unsaved: bool,
    /// Since that question opened, a message was given back to its field: the app stays open.
    given_back: bool,
    /// The window asked to close: exit once the pending write ends.
    closing: bool,
    exiting: bool,
    /// The decoded background image, by path; the path being decoded; a path that failed.
    haze_source: Option<(String, Arc<image::RgbImage>)>,
    haze_decoding: Option<String>,
    haze_failed: Option<String>,
    /// Rendered hazes, newest first, at most [`HAZE_CACHE`] of each target.
    haze_cache: Vec<(haze::Key, iced::widget::image::Handle)>,
    /// Hazes waiting for their debounce or being rendered.
    haze_pending: HashSet<haze::Key>,
    /// Targets with a render running: one at a time each, so renders never pile up.
    haze_rendering: HashSet<haze::Target>,
    haze_renders: usize,
    /// Following, copying from and opening the links of the open thread (HU #35).
    reading: reading::Reading,
    /// What the threads' rows say, and the results not seen yet (HU #6).
    attention: sidebar::Attention,
    /// The threads pinned and settled here (HU #36).
    organized: organize::Organized,
    renaming: rename::Renaming,
    thread_menu: Option<thread_menu::Open>,
    deletion: delete_dialog::Deletion,
    /// The models chosen for the threads, and the menus to choose them (HU #33).
    choices: choices::Choices,
    /// The folders of the projects, and the menus to choose one (HU #38).
    projects: projects::Projects,
    tree: by_project::ByProject,
    side: side_panel::SidePanel,
    details: details::Details,
}

/// After an answer, another one is ignored this long: the next request takes the place of the
/// answered one, so a double click would answer it unread.
pub const ANSWER_PAUSE: Duration = Duration::from_millis(400);

/// The name of who replies, and the dots until it does, come this long after my message.
const WRITER_AFTER: Duration = Duration::from_millis(220);
const DOTS_AFTER: Duration = Duration::from_millis(300);

/// How many rendered hazes are kept of each target (the card's empty and session variants, and the
/// one behind the Settings).
pub const HAZE_CACHE: usize = 3;

/// A haze is rendered only once its inputs stayed the same this long (resizes, slider drags).
pub const HAZE_DEBOUNCE: Duration = Duration::from_millis(150);

/// The longest side a background image is kept at once decoded.
const HAZE_SOURCE_MAX: u32 = 4096;

impl App {
    /// Opens the data in `data_dir`, starts loading the sidebar and checks the agent. If there is
    /// no data dir or it cannot be opened, the app starts anyway and shows the error.
    ///
    /// The agent is checked once, here: the `<agent> is not available` banner stays until the app
    /// restarts, even if the agent becomes available meanwhile.
    pub fn new(data_dir: Option<PathBuf>) -> (Self, Task<Message>) {
        Self::start(data_dir, true)
    }

    /// [`App::new`] without the agent check: it runs no agent nor contacts a server at startup.
    /// For tests that must not depend on what the machine has installed.
    pub fn without_agent_check(data_dir: Option<PathBuf>) -> (Self, Task<Message>) {
        Self::start(data_dir, false)
    }

    fn start(data_dir: Option<PathBuf>, check_agent: bool) -> (Self, Task<Message>) {
        let mut app = Self::closed();
        let Some(data_dir) = data_dir else {
            app.error = Some("The user data folder was not found".into());
            return (app, Task::none());
        };
        let task = app.open_data(data_dir, check_agent);
        (app, task)
    }

    /// The app without its data.
    fn closed() -> Self {
        Self {
            core: None,
            sidebar: Sidebar::default(),
            chat: None,
            background: HashMap::new(),
            draft: None,
            creating: None,
            field_place: motion::Place::default(),
            composer: text_editor::Content::new(),
            unsent: HashMap::new(),
            attachments: Default::default(),
            viewer: None,
            loading: HashMap::new(),
            running: HashMap::new(),
            scratch: None,
            now: SystemTime::now(),
            answered: None,
            agent_error: None,
            sidebar_error: None,
            picking_folder: false,
            terminals: HashMap::new(),
            terminal_visible: false,
            terminal_config: None,
            selected_project: None,
            notice: None,
            error: None,
            failed_copy: None,
            check_agent: true,
            theme: theme::Mode::default().theme(),
            palette: theme::Mode::default().palette(),
            sidebar_drag: None,
            window_id: None,
            window_size: WINDOW_SIZE,
            agent_checked: false,
            agent_slow: false,
            backdrop: glass::Backdrop::default(),
            screen: Screen::Chat,
            chat_background: background::Preference::default(),
            background_missing: false,
            background_busy: false,
            settings_error: None,
            preview_conversation: false,
            preference_writer: background::save,
            saving: false,
            save_again: false,
            mode: theme::Mode::default(),
            scale_factor: None,
            card_size: None,
            preview_size: None,
            sidebar_size: None,
            unsaved: false,
            close: None,
            leaves_unsaved: false,
            given_back: false,
            closing: false,
            exiting: false,
            haze_source: None,
            haze_decoding: None,
            haze_failed: None,
            haze_cache: Vec::new(),
            haze_pending: HashSet::new(),
            haze_rendering: HashSet::new(),
            haze_renders: 0,
            reading: reading::Reading::default(),
            attention: sidebar::Attention::default(),
            organized: organize::Organized::default(),
            renaming: rename::Renaming::default(),
            thread_menu: None,
            deletion: delete_dialog::Deletion::default(),
            choices: choices::Choices::default(),
            projects: projects::Projects::default(),
            tree: by_project::ByProject::default(),
            side: side_panel::SidePanel::default(),
            details: details::Details::default(),
        }
    }

    /// Opens the data in `data_dir` ([`App::new`]).
    fn open_data(&mut self, data_dir: PathBuf, check_agent: bool) -> Task<Message> {
        match Core::initialize(data_dir.clone()) {
            Ok(core) => {
                let sidebar = Task::perform(load_sidebar(core.clone()), Message::SidebarLoaded);
                let task = if check_agent {
                    Task::batch([
                        sidebar,
                        Task::stream(check_agent_status(core.clone())),
                    ])
                } else {
                    sidebar
                };
                self.chat_background = background::load(core.data_dir());
                if self
                    .chat_background
                    .image_path
                    .as_ref()
                    .is_some_and(|path| !Path::new(path).exists())
                {
                    self.background_missing = true;
                    self.settings_error = Some(background::MISSING.to_owned());
                }
                let folder = core.data_dir();
                let folder = folder.canonicalize().unwrap_or_else(|_| folder.into());
                self.scratch = Some(folder.join("scratch"));
                self.core = Some(core);
                self.draft = Some(Draft::default());
                task
            }
            Err(error) => {
                self.error = Some(startup::data_error(&data_dir, error));
                Task::none()
            }
        }
    }

    /// Handles `message`, then starts what the haze needs for the new state ([`App::haze_key`]).
    pub fn update(&mut self, message: Message) -> Task<Message> {
        // Nothing ticks then: the times of the threads are right whenever something happens.
        if !self.ticks() {
            self.now = SystemTime::now();
        }
        let place = self.thread_place();
        let side_place = self.side_chat_place();
        let shown = self.selected().map(str::to_owned);
        let screen = self.screen;
        let folder = self.shown_folder().map(str::to_owned);
        let project = self.details_project().map(str::to_owned);
        // The agent may have changed the folder, or another program while the window was behind.
        let changed = match &message {
            Message::WindowFocused(focused) => *focused,
            // Also one beside a thread.
            Message::Finished { conversation_id, .. } => {
                let mut chats = self.chats().map(|chat| &chat.conversation);
                shown.as_ref() == Some(conversation_id)
                    || folder.is_some()
                        && chats.any(|it| it.id == *conversation_id && it.repository_path == folder)
            }
            _ => false,
        };
        self.follow_use(&message);
        let put_back = self.put_back_if_asked(&message);
        let mut task = self.handle(message);
        if let Some(put_back) = put_back {
            task = Task::batch([task, put_back]);
        }
        self.leave_title();
        if let Some(seen) = self.see() {
            task = Task::batch([task, seen]);
        }
        if let Some(chat) = &mut self.chat {
            chat.work.hold(self.reading.following());
        }
        self.hold_side_chats();
        self.leave_menu(shown.as_deref());
        if self.has_dialog() || self.screen != screen || self.selected() != shown.as_deref() {
            self.projects.close();
        }
        if self.thread_place().is_some_and(|now| Some(now) != place) {
            task = Task::batch([task, self.restore_reading()]);
        }
        if self.side_chat_place().is_some_and(|now| Some(now) != side_place) {
            task = Task::batch([task, self.restore_side_chat()]);
        }
        if let Some(ended) = self.end_side_chats() {
            task = Task::batch([task, ended]);
        }
        let another = self.selected() != shown.as_deref();
        if another {
            self.side.hold();
            self.details.hold();
        }
        let moved = changed || another || self.shown_folder() != folder.as_deref();
        if moved && !self.details_visible() && let Some(place) = self.place_shown() {
            task = Task::batch([task, place]);
        }
        if moved && self.side_tab().is_some() {
            task = Task::batch([task, self.show_tab()]);
        }
        if (moved || self.details_project() != project.as_deref()) && self.details_visible() {
            task = Task::batch([task, self.details_shown()]);
        }
        if let Some(pages) = self.follow_pages() {
            task = Task::batch([task, pages]);
        }
        quit::set_busy(self.is_busy());
        let mut more = self.request_haze();
        more.extend(self.request_icons());
        if more.is_empty() {
            task
        } else {
            Task::batch(std::iter::once(task).chain(more))
        }
    }

    fn handle(&mut self, message: Message) -> Task<Message> {
        match message {
            message if self.deletion.ignores(&message) => {}
            // Shortcuts of what is behind the question.
            Message::NewConversation
            | Message::ToggleTerminal
            | Message::ToggleSidebar
            | Message::ToggleSettings
            | Message::SidePanel(side_panel::Event::Toggle | side_panel::Event::ToggleDiff)
                if self.has_dialog() => {}
            // That screen has no Settings, and they would be open after it.
            Message::ToggleSettings if self.failed_copy.is_some() => {}
            Message::SidebarLoaded(Ok(sidebar)) if self.projects.is_older(&sidebar) => {
                return self.reload_sidebar();
            }
            Message::SidebarLoaded(Ok(mut sidebar)) => {
                self.renaming.apply(&mut sidebar);
                self.deletion.apply(&mut sidebar);
                self.choices.apply(&mut sidebar);
                self.attention.load(&sidebar);
                self.sidebar = sidebar;
                self.sidebar_error = None;
                self.place_open_threads();
                if self
                    .draft()
                    .is_some_and(|draft| !draft.chosen && draft.repository.is_none())
                {
                    return self.suggest_repository();
                }
            }
            // Not fatal: keep the previous sidebar and the open chat.
            Message::SidebarLoaded(Err(error)) => self.sidebar_error = Some(error),
            Message::AgentStatus(error) => {
                self.agent_checked = true;
                self.agent_error = error;
                // Ready for when the menu opens: it takes some seconds.
                if self.agent_error.is_none() {
                    return self.load_models();
                }
            }
            Message::AgentSlow => self.agent_slow = true,
            Message::Open(id) => {
                let Some(conversation) = self.sidebar.conversation(&id).cloned() else {
                    return Task::none();
                };
                self.screen = Screen::Chat;
                let terminal = self.show_conversation(conversation);
                return Task::batch([self.load_messages(id), terminal]);
            }
            Message::MessagesLoaded {
                conversation_id,
                result,
            } => {
                if let Some(loads) = self.loading.get_mut(&conversation_id) {
                    *loads -= 1;
                    if *loads == 0 {
                        self.loading.remove(&conversation_id);
                    }
                }
                let running = self.running.contains_key(&conversation_id);
                if let Some(chat) = self.chat_mut(&conversation_id) {
                    match result {
                        Ok(mut thread) => {
                            let images = std::mem::take(&mut thread.images);
                            chat.load(thread, running);
                            return chat.load_pictures(images);
                        }
                        Err(error) => chat.load_failed(error),
                    }
                }
            }
            Message::Edit(action) => {
                if action.is_edit() {
                    self.attachments.clear_notices();
                }
                self.composer.perform(action);
            }
            Message::Attach(event) => return self.attach_event(event),
            Message::Viewer(event) => return self.viewer_event(event),
            Message::Send => return self.send(),
            Message::Escape if self.close.is_some() => return self.handle(Message::CancelClose),
            Message::Escape if self.is_viewing() => {
                return self.viewer_event(viewer::Event::Close);
            }
            Message::Escape if self.choices.is_open() => return self.close_menu(),
            Message::Escape if self.projects.is_open() => self.projects.close(),
            Message::Escape if self.asks_to_publish() => self.cancel_publishing(),
            Message::Escape if self.projects.has_dialog() => {
                return self.organize_projects(projects::Event::CancelRemove);
            }
            Message::Escape if self.deletion.has_dialog() => {
                return self.delete(delete_dialog::Event::Cancel);
            }
            Message::Escape if self.details.has_dialog() => {
                return self.details_event(details::Event::Script(details::Script::Cancel));
            }
            Message::Escape => {
                let cancel = self.shown_terminals().find_map(paste_dialog::cancel);
                if let Some(cancel) = cancel {
                    return self.handle(cancel);
                }
                if self.title_field().is_some() && !self.terminal_focused() {
                    return self.rename(rename::Event::Cancel);
                }
                if !self.terminal_focused() && let Some(escape) = self.side_escape() {
                    return escape;
                }
                // Esc in a focused terminal belongs to its shell (vim, less, …), and with text in
                // the field it must not stop a long reply by accident.
                if self.terminal_focused() || self.has_text() {
                    return Task::none();
                }
                return self.handle(Message::Stop);
            }
            Message::Stop => {
                if let Some(id) = self.selected() {
                    return self.stop(id);
                }
            }
            Message::Agent(notification) => {
                let id = notification.conversation_id.clone();
                if !self.is_side(&id) {
                    self.attention.follow(&notification);
                }
                if notification.event == AgentEvent::Started
                    && let Some(run) = self.running.get_mut(&id)
                {
                    run.reply = Some(notification.message_id.clone());
                }
                let open = self.selected() == Some(id.as_str()) || self.shows_side(&id);
                let Some(chat) = self.chat_mut(&id) else {
                    return Task::none();
                };
                chat.receive(notification);
                if open && chat.pending() >= REPARSE_BYTES {
                    chat.parse_last();
                }
                if chat.is_behind() && !self.loading.contains_key(&id) {
                    return self.load_messages(id);
                }
            }
            Message::Finished {
                conversation_id,
                error,
            } => {
                let took = self.elapsed(&conversation_id);
                let sent = self.running.remove(&conversation_id);
                let failed = error.is_some();
                if !self.is_side(&conversation_id) {
                    self.attention.ended(&conversation_id, error.as_deref());
                }
                // Before closing, if it was the last one: it waits until this is stored.
                let seen = self.see().unwrap_or_else(Task::none);
                let close = self.agent_ended(failed);
                if let (Some(_), Some(sent)) = (&error, sent) {
                    self.give_back(Some(&conversation_id), sent.sent);
                }
                let error = error.map(|error| format!("Could not send the message: {error}"));
                if let Some(chat) = self.chat_mut(&conversation_id) {
                    chat.ended(failed, took);
                    chat.set_error(error);
                }
                let open = self.selected() == Some(conversation_id.as_str());
                if open || self.side.side_chat.tab_of(&conversation_id).is_some() {
                    // Show what was saved, not what was streamed.
                    return Task::batch([self.load_messages(conversation_id), seen, close]);
                }
                if let Some(chat) = self.background.remove(&conversation_id) {
                    self.keep_chat(chat);
                }
                return Task::batch([seen, close]);
            }
            Message::Cancelled {
                conversation_id,
                error: Some(error),
            } => {
                if !self.is_side(&conversation_id) {
                    self.attention.not_stopped(&conversation_id, &error);
                }
                if let Some(chat) = self.chat_mut(&conversation_id) {
                    // It may have failed meanwhile: that error says more.
                    chat.add_error(format!("Could not stop: {error}"));
                }
            }
            Message::Cancelled { error: None, .. } => {}
            Message::Respond {
                conversation_id,
                request_id,
                allow,
            } => {
                return self.respond(conversation_id, request_id, allow.into());
            }
            Message::Question(event) => return self.question_event(event),
            Message::Choices(event) => return self.choose(event),
            Message::Projects(event) => return self.organize_projects(event),
            Message::ByProject(event) => return self.tree_event(event),
            Message::SidePanel(event) => return self.side_event(event),
            Message::RestartTerminal(tab) => return self.restart_terminal(tab),
            Message::Browser(event) => return self.browser_event(event),
            Message::Diff(event) => return self.diff_event(event),
            Message::Files(event) => return self.files_event(event),
            Message::Links(event) => return self.links_event(event),
            Message::PullRequest(event) => return self.pull_request_event(event),
            Message::SideChat(event) => return self.side_chat_event(event),
            Message::Details(event) => return self.details_event(event),
            Message::Responded {
                conversation_id,
                request_id,
                error: Some(error),
            } => {
                if let Some(chat) = self.chat_mut(&conversation_id) {
                    chat.lose(request_id);
                    // As above.
                    chat.add_error(format!("The answer did not reach the agent: {error}"));
                }
            }
            Message::Responded { error: None, .. } => {}
            Message::SelectProject(project_id) => return self.select_project(project_id),
            Message::NewConversation => {
                if self.core.is_some() {
                    return self.open_draft();
                }
            }
            Message::PickRepository => {
                if self.draft().is_some() && !self.picking_folder {
                    self.picking_folder = true;
                    return Task::perform(
                        async {
                            rfd::AsyncFileDialog::new()
                                .pick_folder()
                                .await
                                .map(|folder| folder.path().to_path_buf())
                        },
                        Message::FolderPicked,
                    );
                }
            }
            Message::ClearRepository => {
                if let Some(draft) = self.draft.as_mut() {
                    draft.repository = None;
                    draft.chosen = true;
                    return self.place_draft();
                }
            }
            Message::RepositorySuggested(repository) => {
                if let Some(draft) = self.draft.as_mut().filter(|draft| !draft.chosen) {
                    draft.repository = Some(repository);
                    if self.chat.is_none() {
                        return self.place_draft();
                    }
                }
            }
            Message::FolderPicked(None) => self.picking_folder = false,
            Message::FolderPicked(Some(folder)) => {
                self.picking_folder = false;
                if self.draft.is_none() {
                    return Task::none();
                }
                // talo-core's own resolution, the one `create_conversation` runs.
                return Task::perform(
                    talo_core::git::git_repository(folder.to_string_lossy().into_owned()),
                    |result| Message::RepositoryResolved(result.map(DraftRepository::from)),
                );
            }
            Message::RepositoryResolved(result) => {
                if let Some(draft) = self.draft.as_mut() {
                    draft.chosen = true;
                    match result {
                        Ok(repository) => {
                            draft.repository = Some(repository);
                            self.notice = None;
                        }
                        Err(error) => {
                            draft.repository = None;
                            // Another chat may be open by now: it is not its error.
                            if self.chat.is_none() {
                                self.notice = Some(error);
                            }
                        }
                    }
                    if self.chat.is_none() {
                        return self.place_draft();
                    }
                }
            }
            Message::ConversationCreated(Ok(conversation)) => {
                let (Some(core), Some(content)) = (self.core.clone(), self.creating.take()) else {
                    return Task::none();
                };
                // The message was sent from the draft, so its conversation opens and runs it,
                // with anything typed in the draft meanwhile.
                let images = if self.chat.is_none() {
                    self.attachments.take()
                } else {
                    self.attachments.take_kept(&None)
                };
                self.attachments.keep(Some(conversation.id.clone()), images);
                let typed = if self.chat.is_none() {
                    Some(std::mem::take(&mut self.composer))
                } else {
                    self.unsent.remove(&None)
                };
                if let Some(typed) = typed {
                    self.unsent.insert(Some(conversation.id.clone()), typed);
                }
                self.draft = Some(Draft::default());
                self.notice = None;
                self.side.adopt(&conversation.id);
                let terminal = self.show_conversation(conversation);
                let run = self.run_in_chat(content);
                if let Some(chat) = &mut self.chat {
                    chat.begin();
                }
                return Task::batch([
                    Task::perform(load_sidebar(core), Message::SidebarLoaded),
                    terminal,
                    run,
                ]);
            }
            Message::ConversationCreated(Err(error)) => {
                self.notice = Some(format!("Could not create the thread: {error}"));
                if let Some(sent) = self.creating.take() {
                    self.give_back(None, sent);
                }
                return self.agent_ended(true);
            }
            Message::ToggleTerminal => {
                if self.chat.is_none() {
                    return Task::none();
                }
                self.terminal_visible = !self.terminal_visible;
                if self.terminal_visible {
                    self.uncover_chat();
                    return self.show_terminal(true);
                }
                for session in self.sessions_mut() {
                    session.set_focused(false);
                }
            }
            Message::ToggleSidebar => {
                self.follow_width();
                self.sidebar_drag = None;
                return self.change_background(|preference| {
                    preference.sidebar_visible = !preference.sidebar_visible;
                });
            }
            Message::SidebarGrabbed => self.sidebar_drag = Some(None),
            Message::SidebarDragged(x) => {
                if let Some(drag) = &mut self.sidebar_drag {
                    *drag = Some(x);
                    self.follow_width();
                }
            }
            Message::SidebarReleased => {
                if let Some(Some(x)) = self.sidebar_drag.take() {
                    let width = self.sidebar_fit(x) as u16;
                    return self.change_background(|preference| {
                        if x < f32::from(background::SIDEBAR_MIN) {
                            preference.sidebar_visible = false;
                        } else {
                            preference.sidebar_width = width;
                        }
                    });
                }
            }
            Message::WindowResized(id, size) => {
                self.window_size = size;
                self.follow_width();
                // AppKit puts its buttons back when the window changes size.
                return iced::window::run(id, title_bar::center_buttons).discard();
            }
            Message::DragWindow => {
                return self.window_id.map_or_else(Task::none, iced::window::drag);
            }
            Message::ZoomWindow => {
                return self
                    .window_id
                    .map_or_else(Task::none, iced::window::toggle_maximize);
            }
            Message::Startup(message) => return self.handle_startup(message),
            Message::Link(link) => return self.open_link(&link),
            Message::Activity(event) => return self.work(event),
            Message::Reading(event) => return self.read(event),
            Message::GlassInstalled(Ok(())) => {}
            Message::GlassInstalled(Err(reason)) => {
                eprintln!("{}", glass::failure(&reason));
                self.backdrop = glass::Backdrop::Solid;
            }
            Message::WindowOpened(id) => {
                self.window_id = Some(id);
                let quit = iced::window::run(id, |window| {
                    if let Err(reason) = quit::install() {
                        eprintln!("Quitting will not ask about running agents: {reason}");
                    }
                    if let Err(reason) = occlusion::install(window) {
                        eprintln!("Repositories are looked at also out of sight: {reason}");
                    }
                    if let Err(reason) = menu::install() {
                        eprintln!("Could not put the menu bar in: {reason}");
                    }
                });
                let scale = Task::batch([
                    iced::window::scale_factor(id).map(Message::ScaleFactor),
                    by_project::ask_motion(id),
                    quit.discard(),
                ]);
                if self.backdrop == glass::Backdrop::Glass {
                    return Task::batch([
                        iced::window::run(id, glass::install).map(Message::GlassInstalled),
                        scale,
                    ]);
                }
                return scale;
            }
            Message::FlushMarkdown => {
                if let Some(chat) = self.chat.as_mut().filter(|chat| chat.pending() > 0) {
                    chat.parse_last();
                }
                if let Some(chat) = self.shown_side_mut().filter(|chat| chat.pending() > 0) {
                    chat.parse_last();
                }
            }
            Message::OpenSettings => self.screen = Screen::Settings,
            Message::CloseSettings => self.screen = Screen::Chat,
            Message::ToggleSettings => return self.handle(self.settings_button()),
            Message::PickBackground => {
                if self.core.is_some() && !self.background_busy {
                    self.background_busy = true;
                    return Task::perform(
                        async {
                            rfd::AsyncFileDialog::new()
                                .add_filter("Images", &["png", "jpg", "jpeg", "gif", "webp"])
                                .pick_file()
                                .await
                                .map(|file| file.path().to_path_buf())
                        },
                        Message::BackgroundPicked,
                    );
                }
            }
            Message::BackgroundPicked(None) => self.background_busy = false,
            Message::BackgroundPicked(Some(source)) => {
                let Some(core) = self.core.clone() else {
                    self.background_busy = false;
                    return Task::none();
                };
                self.background_busy = true;
                return Task::perform(add_background(core, source), Message::BackgroundSaved);
            }
            Message::BackgroundSaved(Ok(path)) => {
                self.background_busy = false;
                self.background_missing = false;
                self.haze_failed = None;
                return self.change_background(|preference| {
                    preference.image_path = Some(path);
                    preference.haze = true;
                });
            }
            Message::BackgroundSaved(Err(error)) => {
                self.background_busy = false;
                self.settings_error = Some(error);
            }
            Message::RemoveBackground => {
                self.background_missing = false;
                return self.change_background(|preference| preference.image_path = None);
            }
            Message::HazeBackground(on) => {
                // An image that could not be decoded is tried again.
                self.haze_failed = None;
                return self.change_background(|preference| preference.haze = on);
            }
            Message::TranslucentWindow(on) => {
                return self.change_background(|preference| preference.translucent = on);
            }
            Message::DefaultPermission(level) => {
                return self.change_background(|preference| preference.permission = level);
            }
            Message::BackgroundScope(scope) => {
                return self.change_background(|preference| preference.scope = scope);
            }
            // A slider tick changes the state; the release writes it.
            Message::EmptyOpacity(value) => {
                self.chat_background.empty_opacity = background::clamp_opacity(value.into());
                self.settings_error = None;
                self.unsaved = true;
            }
            Message::SessionOpacity(value) => {
                self.chat_background.session_opacity = background::clamp_opacity(value.into());
                self.settings_error = None;
                self.unsaved = true;
            }
            Message::OpacityReleased => return self.save_preference(),
            Message::PreferenceSaved(saved) => {
                self.saving = false;
                if !saved {
                    self.settings_error = Some(background::NOT_SAVED.to_owned());
                } else if self.settings_error.as_deref() == Some(background::NOT_SAVED) {
                    self.settings_error = None;
                }
                if std::mem::take(&mut self.save_again) {
                    return self.save_preference();
                }
                if self.closing {
                    return self.request_close();
                }
            }
            Message::TogglePreview => self.preview_conversation = !self.preview_conversation,
            Message::CardResized(size) => self.card_size = Some(size),
            Message::PreviewResized(size) => self.preview_size = Some(size),
            Message::ScaleFactor(scale) => {
                self.scale_factor = Some(scale);
                return self.center_buttons();
            }
            Message::SidebarResized(size) => self.sidebar_size = Some(size),
            Message::CloseRequested(_) | Message::QuitRequested => return self.request_close(),
            Message::CancelClose => {
                if matches!(
                    self.close,
                    Some(close_dialog::Step::Asking | close_dialog::Step::Unsaved)
                ) {
                    self.close = None;
                    self.leaves_unsaved = false;
                }
            }
            Message::SaveAndClose => {
                if self.close == Some(close_dialog::Step::Unsaved) {
                    self.close = Some(close_dialog::Step::Saving);
                    return self.files_save_all();
                }
            }
            Message::CloseUnsaved => {
                if self.close == Some(close_dialog::Step::Unsaved) {
                    self.close = None;
                    self.leaves_unsaved = true;
                    return self.request_close();
                }
            }
            Message::StopAndClose => {
                if self.close != Some(close_dialog::Step::Asking) {
                    return Task::none();
                }
                self.close = Some(close_dialog::Step::Stopping(self.working()));
                let core = self.core.clone();
                return Task::perform(
                    async move {
                        if let Some(core) = core {
                            core.agents().shutdown(STOP_LIMIT).await;
                        }
                    },
                    |()| Message::AgentsStopped,
                );
            }
            Message::Tick(now) => self.now = now,
            Message::WindowFocused(focused) => {
                self.attention.focus(focused);
                let center = self.center_buttons();
                // It may have changed in System Settings.
                if let Some(id) = self.window_id.filter(|_| focused) {
                    return Task::batch([center, by_project::ask_motion(id)]);
                }
                return center;
            }
            Message::ToggleWorking => self.attention.toggle_working(),
            Message::Organize(event) => return self.organize(event),
            Message::Rename(event) => return self.rename(event),
            Message::ThreadMenu(event) => return self.thread_menu_event(event),
            Message::Delete(event) => return self.delete(event),
            Message::SeenStored => {
                self.attention.stored();
                if self.closing {
                    return self.request_close();
                }
            }
            Message::AgentsStopped => {
                if let Some(close_dialog::Step::Stopping(agents)) = self.close {
                    self.close = Some(close_dialog::Step::Stopped(agents));
                }
                if self.working() == 0 {
                    return self.leave();
                }
                // Each one ends at once now, unless something is stuck.
                return Task::perform(off_thread(|| std::thread::sleep(LAST_WORDS)), |_| {
                    Message::WaitedEnough
                });
            }
            Message::WaitedEnough => return self.leave(),
            Message::HazeSource { path, result } => {
                if self.haze_decoding.as_ref() == Some(&path) {
                    self.haze_decoding = None;
                }
                // The decode of an image replaced meanwhile: neither kept nor reported.
                if self.haze_path() != Some(path.as_str()) {
                    return Task::none();
                }
                match result {
                    Ok(image) => {
                        self.haze_cache.clear();
                        self.haze_source = Some((path, image));
                    }
                    Err(error) => {
                        self.settings_error = Some(background::load_error(error));
                        self.haze_failed = Some(path);
                    }
                }
            }
            Message::HazeDue(key) => {
                let wanted = self.wanted_hazes().contains(&Some(key.clone()))
                    || self.next_haze_key().as_ref() == Some(&key);
                let source = self
                    .haze_source
                    .as_ref()
                    .filter(|(path, _)| *path == key.image)
                    .map(|(_, image)| image.clone());
                let idle = !self.haze_rendering.contains(&key.target);
                match source.filter(|_| wanted && idle && self.cached(&key).is_none()) {
                    Some(source) => {
                        self.haze_rendering.insert(key.target);
                        let rendered = key.clone();
                        return Task::perform(
                            off_thread(move || {
                                let image = haze::render(&source, &rendered);
                                let (width, height) = image.dimensions();
                                iced::widget::image::Handle::from_rgba(
                                    width,
                                    height,
                                    image.into_raw(),
                                )
                            }),
                            move |handle| Message::HazeRendered(key, handle),
                        );
                    }
                    None => {
                        self.haze_pending.remove(&key);
                    }
                }
            }
            Message::HazeRendered(key, handle) => {
                self.haze_rendering.remove(&key.target);
                // A failed render stays pending, so it is not tried again for these inputs.
                let Some(handle) = handle else {
                    return Task::none();
                };
                self.haze_pending.remove(&key);
                self.haze_renders += 1;
                self.haze_cache.retain(|(cached, _)| *cached != key);
                self.haze_cache.insert(0, (key, handle));
                // Each target has its own room: one that is resized does not take that of the rest.
                let mut kept = HashMap::new();
                self.haze_cache.retain(|(cached, _)| {
                    let count = kept.entry(cached.target).or_insert(0);
                    *count += 1;
                    *count <= HAZE_CACHE
                });
            }
            Message::Terminal(event) => {
                self.follow_typing(&event);
                if let Some(session) = self
                    .sessions_mut()
                    .find(|session| session.id() == event.id)
                {
                    return session.update(event).map(Message::Terminal);
                }
            }
        }
        Task::none()
    }

    /// Applies `change` to the chat background preference and writes it to
    /// `<data_dir>/preferences.json`; if it cannot be written, the change stays for this session
    /// and Settings says so ([`background::NOT_SAVED`]).
    fn change_background(
        &mut self,
        change: impl FnOnce(&mut background::Preference),
    ) -> Task<Message> {
        change(&mut self.chat_background);
        self.settings_error = None;
        self.save_preference()
    }

    /// Writes the preference off the UI thread, one write at a time: a change during a write is
    /// written right after it ([`Message::PreferenceSaved`]).
    fn save_preference(&mut self) -> Task<Message> {
        let Some(data_dir) = self.core.as_ref().map(|core| core.data_dir().to_path_buf()) else {
            return Task::none();
        };
        self.unsaved = false;
        if self.saving {
            self.save_again = true;
            return Task::none();
        }
        self.saving = true;
        let (writer, preference) = (self.preference_writer, self.chat_background.clone());
        Task::perform(
            off_thread(move || writer(&data_dir, &preference).is_ok()),
            |saved| Message::PreferenceSaved(saved == Some(true)),
        )
    }

    /// Whether ending the process now would cut something: it closes by [`App::update`] instead.
    pub fn is_busy(&self) -> bool {
        self.working() > 0
            || self.close.is_some()
            || self.unsaved
            || self.saving
            || self.is_storing()
            || !self.side.files.unsaved().is_empty()
    }

    /// A file was saved, or `failed`: once they all are, the closing that waited for them goes on.
    pub(crate) fn files_closing(&mut self, failed: Option<String>) -> Task<Message> {
        if self.close != Some(close_dialog::Step::Saving) {
            return Task::none();
        }
        if let Some(path) = failed {
            self.close = None;
            self.notice = Some(format!("Could not save {path}: open it to see why"));
            return Task::none();
        }
        if !self.side.files.unsaved().is_empty() {
            return Task::none();
        }
        self.close = None;
        self.request_close()
    }

    /// The agents at work, with the one whose thread is being created.
    fn working(&self) -> usize {
        self.running.len() + usize::from(self.creating.is_some()) + self.side.side_chat.creating()
    }

    /// Goes on with the closing, if there is one, when an agent ended or could not begin.
    /// `given_back`: its message is in the field again, so the app stays open with it if it can,
    /// also when others end well after it.
    fn agent_ended(&mut self, given_back: bool) -> Task<Message> {
        self.given_back |= given_back;
        match self.close {
            Some(close_dialog::Step::Asking) if self.working() == 0 => {
                // Nothing is left to ask about.
                if self.given_back {
                    self.close = None;
                    self.leaves_unsaved = false;
                    return Task::none();
                }
                self.request_close()
            }
            Some(close_dialog::Step::Stopped(_)) if self.working() == 0 => self.leave(),
            _ => Task::none(),
        }
    }

    /// Closes the app, or asks first if agents are running.
    fn request_close(&mut self) -> Task<Message> {
        if matches!(
            self.close,
            Some(close_dialog::Step::Stopping(_) | close_dialog::Step::Stopped(_))
        ) {
            // `closing`: they are stopped, only a write was pending.
            return if self.closing {
                self.leave()
            } else {
                Task::none()
            };
        }
        if self.close == Some(close_dialog::Step::Saving) {
            return Task::none();
        }
        if !self.leaves_unsaved && !self.side.files.unsaved().is_empty() {
            self.closing = false;
            return self.ask_to_close(close_dialog::Step::Unsaved);
        }
        if self.working() == 0 {
            self.close = None;
            return self.leave();
        }
        self.closing = false;
        // Asked again while it asks: what was given back meanwhile still counts.
        if self.close.is_none() {
            self.given_back = false;
        }
        self.ask_to_close(close_dialog::Step::Asking)
    }

    fn ask_to_close(&mut self, step: close_dialog::Step) -> Task<Message> {
        self.close = Some(step);
        let unfocus = self.release_keyboard();
        let show = self
            .window_id
            .map_or_else(Task::none, instance::bring_to_front);
        Task::batch([unfocus, show])
    }

    /// Whether a question about closing or deleting covers the window.
    fn has_dialog(&self) -> bool {
        self.close.is_some()
            || self.deletion.has_dialog()
            || self.projects.has_dialog()
            || self.details.has_dialog()
            || self.is_viewing()
    }

    /// AppKit may put them back without another size: after a panel of its own, or in another screen.
    fn center_buttons(&self) -> Task<Message> {
        self.window_id.map_or_else(Task::none, |id| {
            iced::window::run(id, title_bar::center_buttons).discard()
        })
    }

    /// Esc and the rest of the keys are for the question that opens.
    fn release_keyboard(&mut self) -> Task<Message> {
        for session in self.sessions_mut() {
            session.set_focused(false);
        }
        iced::advanced::widget::operate(iced::advanced::widget::operation::focusable::unfocus())
    }

    /// Exits once the pending writes end.
    fn leave(&mut self) -> Task<Message> {
        self.closing = true;
        if self.unsaved && !self.saving {
            return self.save_preference();
        }
        if self.saving || self.is_storing() {
            return Task::none();
        }
        self.exit()
    }

    /// Whether something about the threads is being written.
    fn is_storing(&self) -> bool {
        self.attention.is_storing()
            || self.organized.is_storing()
            || self.renaming.is_storing()
            || self.deletion.is_deleting()
            || self.choices.is_storing()
            || self.projects.is_storing()
            || self.details.is_storing()
    }

    /// Exits the app (iced's `exit`), once nothing is left to write.
    fn exit(&mut self) -> Task<Message> {
        self.exiting = true;
        // iced waits for what waits for it, before `run` returns.
        talo_core::search_path::stop();
        iced::exit()
    }

    /// The hazes wanted now: the chat's, the preview's and the sidebar glow.
    fn wanted_hazes(&self) -> [Option<haze::Key>; 3] {
        [
            self.haze_key(),
            self.preview_haze_key(),
            self.sidebar_glow_key(),
        ]
    }

    /// Starts what the haze needs now: decoding the background image, then (debounced) each
    /// wanted haze that is neither cached nor pending.
    fn request_haze(&mut self) -> Vec<Task<Message>> {
        let Some(path) = self.haze_path().map(str::to_owned) else {
            return Vec::new();
        };
        if self.haze_source.as_ref().map(|(source, _)| source) != Some(&path) {
            if self.haze_decoding.as_ref() == Some(&path) || self.haze_failed.as_ref() == Some(&path)
            {
                return Vec::new();
            }
            self.haze_decoding = Some(path.clone());
            let file = PathBuf::from(&path);
            return vec![Task::perform(
                off_thread(move || decode_haze(&file)),
                move |result| Message::HazeSource {
                    path,
                    result: result.unwrap_or_else(|| Err("decoder stopped".into())),
                },
            )];
        }
        let mut tasks = Vec::new();
        // The one of the card goes first, and then the one it turns into.
        let next = self.next_haze_key().filter(|_| self.haze_image().is_some());
        for key in self.wanted_hazes().into_iter().chain([next]).flatten() {
            // While its target renders, the wanted key waits: `HazeRendered` asks again.
            if self.cached(&key).is_none()
                && !self.haze_rendering.contains(&key.target)
                && self.haze_pending.insert(key.clone())
            {
                // A size or an opacity may be on its way to another; not a card that only turns.
                let turns = key.target == haze::Target::Card
                    && self.haze_cache.iter().any(|(it, _)| {
                        (it.target, it.width, it.height) == (key.target, key.width, key.height)
                            && it.layer.session != key.layer.session
                    });
                tasks.push(if turns {
                    Task::done(Message::HazeDue(key))
                } else {
                    Task::perform(off_thread(|| std::thread::sleep(HAZE_DEBOUNCE)), move |_| {
                        Message::HazeDue(key)
                    })
                });
            }
        }
        tasks
    }

    fn cached(&self, key: &haze::Key) -> Option<&iced::widget::image::Handle> {
        self.haze_cache
            .iter()
            .find(|(cached, _)| cached == key)
            .map(|(_, handle)| handle)
    }

    /// The haze to draw for `target`: the wanted one, or while it renders the last one of that
    /// image and target (so a resize shows the previous haze stretched, not nothing).
    fn shown_haze(&self, key: Option<haze::Key>) -> Option<&iced::widget::image::Handle> {
        let key = key?;
        self.cached(&key).or_else(|| {
            self.haze_cache
                .iter()
                .find(|(cached, _)| {
                    // Any opacity (a slider being dragged), never another variant; the glow
                    // only at its width (folding the sidebar must not stretch it).
                    cached.target == key.target
                        && cached.image == key.image
                        && cached.layer.session == key.layer.session
                        && cached.layer.transcript == key.layer.transcript
                        && (key.target != haze::Target::Sidebar || cached.width == key.width)
                })
                .map(|(_, handle)| handle)
        })
    }

    /// Whether the open chat is empty (Talo's `sessionEmpty`): a draft, or a conversation with no
    /// messages and no reply running.
    fn session_empty(&self) -> bool {
        self.chat
            .as_ref()
            .is_none_or(|chat| chat.messages.is_empty() && !self.is_running())
    }

    /// Back to the draft, with its text and its repo. An untouched one starts again, to suggest the
    /// repo used last now.
    fn open_draft(&mut self) -> Task<Message> {
        self.screen = Screen::Chat;
        self.keep_unsent();
        self.leave_chat();
        self.composer = self.unsent.remove(&None).unwrap_or_default();
        self.attachments.show(&None);
        self.notice = None;
        let draft = self.draft.get_or_insert_default();
        if !draft.chosen && self.composer.text().trim().is_empty() && self.attachments.is_empty() {
            *draft = Draft::default();
            return self.suggest_repository();
        }
        // The project of the thread that was open is not that of its repository.
        self.place_draft()
    }

    /// Keeps what is typed in the message field for when its conversation or the draft is shown
    /// again; the field is left empty.
    fn keep_unsent(&mut self) {
        let images = self.attachments.take();
        self.attachments.keep(self.selected().map(str::to_owned), images);
        let typed = std::mem::take(&mut self.composer);
        if !typed.text().trim().is_empty() {
            self.unsent
                .insert(self.selected().map(str::to_owned), typed);
        }
    }

    /// Gives what could not be sent back to the message field it came from (`None`: the
    /// draft's), open or not, unless something else was typed there meanwhile.
    fn give_back(&mut self, conversation_id: Option<&str>, sent: attachments::Outgoing) {
        self.give_back_images(conversation_id, sent.images);
        let field = if self.selected() == conversation_id {
            &mut self.composer
        } else if let Some(id) = conversation_id.filter(|id| self.is_side(id)) {
            match self.side.side_chat.composer_of(id) {
                Some(field) => field,
                // It was closed.
                None => return,
            }
        } else {
            self.unsent
                .entry(conversation_id.map(str::to_owned))
                .or_default()
        };
        if field.text().trim().is_empty() {
            *field = text_editor::Content::with_text(&sent.text);
        }
    }

    /// Proposes the folder of the project in use in the draft or, without one, looks up the repo of
    /// the most recently updated conversation that has one, to suggest it
    /// ([`Message::RepositorySuggested`]); nothing if it is not a repo any more.
    fn suggest_repository(&mut self) -> Task<Message> {
        if let Some(proposed) = self.propose_project() {
            return proposed;
        }
        // One whose folder is gone has no new threads.
        let gone = self.place_draft();
        let last = self
            .sidebar
            .recent_chats()
            .into_iter()
            .find_map(|conversation| conversation.repository_path.clone());
        match last {
            Some(path) => {
                Task::future(talo_core::git::git_repository(path)).then(|result| match result {
                    Ok(repository) => Task::done(Message::RepositorySuggested(repository.into())),
                    Err(_) => Task::none(),
                })
            }
            None => gone,
        }
    }

    /// Closes the open conversation, if any; it is kept if there is something to come back to.
    fn leave_chat(&mut self) {
        if let Some(chat) = self.chat.take() {
            self.keep_chat(chat);
        }
    }

    /// Keeps `chat`, not open, while it runs or has an error to show.
    fn keep_chat(&mut self, mut chat: Chat) {
        let id = chat.conversation.id.clone();
        if chat.keep(self.running.contains_key(&id)) {
            self.background.insert(id, chat);
        }
    }

    /// Opens `conversation` in the central panel as it was left, with its unsent text; its project receives the
    /// next new conversation. With the panel shown, its terminal is shown too, not focused.
    fn show_conversation(&mut self, conversation: Conversation) -> Task<Message> {
        self.selected_project = conversation.project_id.clone();
        self.keep_unsent();
        self.composer = self
            .unsent
            .remove(&Some(conversation.id.clone()))
            .unwrap_or_default();
        self.attachments.show(&Some(conversation.id.clone()));
        self.leave_chat();
        let mut chat = match self.background.remove(&conversation.id) {
            Some(chat) => Chat {
                conversation,
                ..chat
            },
            None => Chat::new(conversation),
        };
        // Nothing was parsed while it was not open.
        chat.parse_last();
        self.chat = Some(chat);
        let end = self.reading.open();
        if self.terminal_visible {
            Task::batch([end, self.show_terminal(false)])
        } else {
            end
        }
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
        for session in self.sessions_mut() {
            session.set_focused(false);
        }
        if let Some(session) = self.terminals.get_mut(&id) {
            session.set_focused(focus);
        }
        if focus {
            let unfocus = iced::advanced::widget::operate(
                iced::advanced::widget::operation::focusable::unfocus(),
            );
            return Task::batch([started, unfocus]);
        }
        started
    }

    /// A terminal that is shown has the keyboard.
    fn terminal_focused(&self) -> bool {
        self.shown_terminals().any(TerminalSession::is_focused)
    }

    /// The open conversation's terminal and the one of the side panel, those that are shown.
    fn shown_terminals(&self) -> impl Iterator<Item = &TerminalSession> {
        let under = self
            .selected()
            .filter(|_| self.terminal_visible)
            .and_then(|id| self.terminals.get(id));
        let side = self.side_tab().and_then(|(tab, _)| self.side_terminal(tab));
        under.into_iter().chain(side)
    }

    /// Every terminal, shown or not.
    fn sessions_mut(&mut self) -> impl Iterator<Item = &mut TerminalSession> {
        self.terminals.values_mut().chain(self.side.terminals.values_mut())
    }

    /// The chats there are: the open one, those kept, and those beside a thread.
    fn chats(&self) -> impl Iterator<Item = &Chat> {
        self.chat.iter().chain(self.background.values()).chain(self.side.side_chat.chats())
    }

    /// The chat of `conversation_id`, open, kept or beside a thread; results for any other are dropped.
    fn chat_mut(&mut self, conversation_id: &str) -> Option<&mut Chat> {
        match &mut self.chat {
            Some(chat) if chat.conversation.id == conversation_id => Some(chat),
            _ => match self.background.get_mut(conversation_id) {
                Some(chat) => Some(chat),
                None => self.side.side_chat.chat_mut(conversation_id),
            },
        }
    }

    /// Stops the reply of `id`, if it runs.
    fn stop(&self, id: &str) -> Task<Message> {
        let Some(core) = self.core.clone().filter(|_| self.running.contains_key(id)) else {
            return Task::none();
        };
        let id = id.to_owned();
        Task::perform(
            async move {
                let result = core.agents().cancel(id.clone(), |_| {}).await;
                (id, result.err().map(|error| error.to_string()))
            },
            |(conversation_id, error)| Message::Cancelled {
                conversation_id,
                error,
            },
        )
    }

    fn load_messages(&mut self, id: String) -> Task<Message> {
        let Some(core) = self.core.clone() else {
            return Task::none();
        };
        *self.loading.entry(id.clone()).or_default() += 1;
        Task::perform(
            async move {
                let result = core
                    .agents()
                    .thread(id.clone())
                    .await
                    .map_err(|error| format!("Could not load the messages: {error}"));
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
        self.composer = text_editor::Content::new();
        let content = attachments::Outgoing {
            text: content,
            images: self.attachments.take(),
        };
        if let (Some(core), Some(draft)) = (self.core.clone(), self.draft()) {
            // The draft's first message creates its conversation, then runs in it.
            let project_id = self.selected_project.clone();
            let repository = draft.repository.as_ref().map(|repo| repo.path.clone());
            let new = NewConversation {
                project_id,
                title: conversation_title(&content.text),
                repository_path: repository,
                model: self.model().cloned(),
                permission: self.permission().unwrap_or_default(),
            };
            self.creating = Some(content);
            return Task::perform(
                async move { core.create(new).await.map_err(|error| error.to_string()) },
                Message::ConversationCreated,
            );
        }
        self.run_in_chat(content)
    }

    /// Sends `sent` in the open conversation.
    fn run_in_chat(&mut self, sent: attachments::Outgoing) -> Task<Message> {
        match self.selected().map(str::to_owned) {
            Some(id) => self.run_in(&id, sent),
            None => Task::none(),
        }
    }

    /// Sends `sent` in `id`, the open conversation or one beside a thread: my message and the empty
    /// reply show at once.
    fn run_in(&mut self, id: &str, sent: attachments::Outgoing) -> Task<Message> {
        let core = self.core.clone();
        let (Some(core), Some(chat)) = (core, self.chat_mut(id)) else {
            return Task::none();
        };
        let id = chat.conversation.id.clone();
        let directory = chat.conversation.repository_path.clone();
        let model = chat.conversation.model.clone();
        let permission = chat.conversation.permission;
        chat.post(&sent.text, sent.pictures());
        let end = match self.side.side_chat.reading_mut(&id) {
            Some(reading) => reading.go_to_end(),
            None => self.reading.go_to_end(),
        };
        self.now = SystemTime::now();
        let (content, images) = (sent.text.clone(), sent.images());
        let run = Run {
            sent,
            started: self.now,
            reply: None,
        };
        self.running.insert(id.clone(), run);
        if !self.is_side(&id) {
            self.attention.started(&id);
        }
        let put_back = self.put_back(&id);
        let run = Task::stream(run_agent(core, id, (content, images), model, permission, directory));
        Task::batch([end, run].into_iter().chain(put_back))
    }

    /// Window shortcuts ([`shortcut`]) for keys no widget captured; the message field maps its own.
    /// While a streaming reply has an unparsed tail, a [`MARKDOWN_FLUSH`] tick parses it; with
    /// glass, the window's opening puts the effect view in.
    pub fn subscription(&self) -> Subscription<Message> {
        let mut subscriptions = vec![keyboard::listen().filter_map(shortcut)];
        if self.markdown_pending() {
            subscriptions.push(iced::time::every(MARKDOWN_FLUSH).map(|_| Message::FlushMarkdown));
        }
        if self.ticks() {
            let second = iced::time::every(Duration::from_secs(1));
            subscriptions.push(second.map(|_| Message::Tick(SystemTime::now())));
        }
        // The window's opening puts the glass in and asks the scale factor; a later change of the
        // scale factor (another screen) comes as `Rescaled`.
        subscriptions.push(iced::window::open_events().map(Message::WindowOpened));
        // `main` turns off exit-on-close, so a pending preference write ends first.
        subscriptions.push(iced::window::close_requests().map(Message::CloseRequested));
        subscriptions.push(Subscription::run(quit::requests).map(|()| Message::QuitRequested));
        subscriptions.push(Subscription::run(menu::chosen));
        subscriptions.push(iced::window::events().filter_map(|(_, event)| match event {
            iced::window::Event::Rescaled(scale) => Some(Message::ScaleFactor(scale)),
            iced::window::Event::Focused => Some(Message::WindowFocused(true)),
            iced::window::Event::Unfocused => Some(Message::WindowFocused(false)),
            iced::window::Event::FileDropped(file) => {
                Some(Message::Attach(attachments::Event::Dropped(file)))
            }
            _ => None,
        }));
        subscriptions.push(iced::window::events().filter_map(|(id, event)| match event {
            iced::window::Event::Opened { size, .. } | iced::window::Event::Resized(size) => {
                Some(Message::WindowResized(id, size))
            }
            _ => None,
        }));
        let folders = self.project_folders();
        if !folders.is_empty() {
            subscriptions.push(Subscription::run_with(folders, |folders| {
                projects::missing_folders(folders)
            }));
        }
        let visible = Subscription::run(occlusion::visible);
        subscriptions.push(visible.map(|seen| Message::ByProject(by_project::Event::Visible(seen))));
        for project in self.listed_projects() {
            subscriptions.push(Subscription::run_with(project, by_project::listed));
        }
        for worktree in self.counted_worktrees() {
            let changed = |worktree: &PathBuf| by_project::changed(worktree);
            subscriptions.push(Subscription::run_with(worktree, changed));
        }
        let folders = self.thread_folders();
        if !folders.is_empty() {
            let placed = |folders: &Vec<String>| by_project::folders(folders);
            subscriptions.push(Subscription::run_with(folders, placed));
        }
        if self.sidebar_drag.is_some() {
            subscriptions.push(iced::event::listen_with(drag_event));
        }
        if self.side.is_dragged() {
            subscriptions.push(iced::event::listen_with(side_panel::drag_event));
        }
        if self.launcher_has_keys() {
            subscriptions.push(iced::event::listen_with(side_panel::launcher_key));
        }
        subscriptions.extend(self.checks_watch());
        subscriptions.push(Subscription::run(web_view::told));
        if self.shown_browser().is_some() {
            subscriptions.push(iced::event::listen_with(side_panel::browser::browser_key));
        }
        if self.title_field().is_some() {
            subscriptions.push(iced::event::listen_with(rename::title_key));
        }
        Subscription::batch(subscriptions)
    }

    /// The streaming reply of a conversation on screen has text not parsed as markdown yet.
    pub fn markdown_pending(&self) -> bool {
        self.chat.iter().chain(self.side_chat()).any(|chat| chat.pending() > 0)
    }

    /// The app with the `mode` palette instead of the default (dark).
    pub fn with_theme(mut self, mode: theme::Mode) -> Self {
        self.mode = mode;
        self.theme = mode.theme();
        self.palette = mode.palette();
        self
    }

    /// The app over `backdrop` (default: [`glass::Backdrop::Solid`]). With glass, the window must
    /// be transparent; the effect view is put in when the window opens ([`Message::WindowOpened`]).
    pub fn with_backdrop(mut self, backdrop: glass::Backdrop) -> Self {
        self.backdrop = backdrop;
        self
    }

    /// The window's clear color and default text: transparent over the glass, else `background`.
    pub fn window_style(&self) -> iced::theme::Style {
        iced::theme::Style {
            background_color: match self.backdrop {
                glass::Backdrop::Glass => iced::Color::TRANSPARENT,
                glass::Backdrop::Solid => self.palette.background,
            },
            text_color: self.palette.foreground,
        }
    }

    /// What the sidebar sits on: the glass tint, or the solid `sidebar`.
    fn sidebar_surface(&self) -> styles::Surface {
        match self.backdrop {
            glass::Backdrop::Glass => styles::Surface {
                color: iced::Color {
                    a: 1.0,
                    ..glass::TINT
                },
                alpha: glass::TINT.a,
            },
            glass::Backdrop::Solid => styles::Surface {
                color: self.palette.sidebar,
                alpha: 1.0,
            },
        }
    }

    /// The fill of the window under the sidebar.
    pub fn shell_fill(&self) -> iced::Color {
        self.sidebar_surface().fill()
    }

    /// Talo's theme ([`theme::Mode::theme`]): the window background and text colors.
    pub fn theme(&self) -> iced::Theme {
        self.theme.clone()
    }

    /// The sidebar (unless hidden), a 1-px line, and the chat or Settings on the rest of the
    /// window. The line is grabbed on a strip of [`EDGE_GRIP`] over it.
    pub fn view(&self) -> Element<'_, Message> {
        let p = self.palette;
        if let Some(failed) = &self.failed_copy {
            return container(column![self.top_bar(true, space()), failed.view(p)])
                .style(styles::pane(p))
                .into();
        }
        let surface = self.sidebar_surface();
        let key = self.haze_key();
        let awaited = key.is_some() && self.haze_failed.is_none();
        let haze = motion::backdrop(self.shown_haze(key).cloned(), awaited, self.moves());
        let haze = iced::widget::sensor(haze).on_resize(Message::CardResized);
        let chat = iced::widget::stack![self.shade_view(), self.panel_view(), self.details_view(), self.undo_view()];
        let sides = split::split(chat, self.side_view(), self.side_widths(), self.side_moves());
        let main = container(iced::widget::stack![haze, sides])
            .id("main")
            .style(styles::pane(p))
            .width(Fill)
            .height(Fill);
        let content: Element<'_, Message> = match self.sidebar_width() {
            Some(width) => {
                let edge = iced::widget::mouse_area(space().width(EDGE_GRIP).height(Fill))
                    .interaction(iced::mouse::Interaction::ResizingHorizontally)
                    .on_press(Message::SidebarGrabbed)
                    // A click too quick for [`drag_event`]'s subscription still ends here.
                    .on_release(Message::SidebarReleased);
                iced::widget::stack![
                    row![
                        self.sidebar_view(width),
                        rule::vertical(1).style(styles::divider(surface.on(p.sidebar_border))),
                        main
                    ],
                    row![space().width(width - (EDGE_GRIP - 1.0) / 2.0), edge],
                ]
                .into()
            }
            None => main.into(),
        };
        let content = container(content)
            .style(styles::shell(p, surface))
            .width(Fill)
            .height(Fill);
        let dialog = self
            .close
            .map(|step| match step {
                close_dialog::Step::Unsaved | close_dialog::Step::Saving => {
                    let files = self.side.files.unsaved();
                    let files: Vec<_> = files.into_iter().map(|(_, path)| path).collect();
                    close_dialog::unsaved_view(p, step, &files)
                }
                _ => close_dialog::view(p, step, self.working()),
            })
            .or_else(|| self.delete_view())
            .or_else(|| self.removal_view())
            .or_else(|| self.script_dialog_view())
            .or_else(|| self.viewer_view());
        paste_dialog::over(content.into(), dialog)
    }

    /// `content` in a bar of [`TOP_BAR`] that moves the window. `leftmost`: it is under the
    /// window's buttons, so it starts after them.
    fn top_bar<'a>(
        &self,
        leftmost: bool,
        content: impl Into<Element<'a, Message>>,
    ) -> Element<'a, Message> {
        iced::widget::mouse_area(
            container(content)
                .width(Fill)
                .height(TOP_BAR)
                .align_y(Center)
                .padding(Padding {
                    top: 0.0,
                    right: 12.0,
                    bottom: 0.0,
                    left: if leftmost { WINDOW_BUTTONS } else { 24.0 },
                }),
        )
        .on_press(Message::DragWindow)
        .on_double_click(Message::ZoomWindow)
        .into()
    }

    /// The button that hides or shows the sidebar (Cmd+B).
    fn sidebar_toggle(&self, kind: Icon) -> Element<'_, Message> {
        container(nav_button(
            self.palette,
            self.sidebar_surface(),
            kind,
            None,
            false,
            Some(Message::ToggleSidebar),
        ))
        .id("sidebar-toggle")
        .into()
    }

    /// The top bar's share of the window's buttons and the button that hides the sidebar, then
    /// the threads, and at the bottom `Settings`, under the agent's status line if it is not ready.
    fn sidebar_view(&self, width: f32) -> Element<'_, Message> {
        let p = self.palette;
        let surface = self.sidebar_surface();
        let in_settings = self.screen == Screen::Settings;
        let status = self.agent_note().map(|note| {
            let dot = container(space()).width(6).height(6);
            let status = row![dot.style(styles::dot(self.agent_dot())), text(note).size(12)];
            container(status.spacing(21).align_y(Center))
                .height(32)
                .padding([0, 13])
                .align_y(Center)
                .style(styles::tinted(p.muted_foreground))
        });
        let bottom = column![
            rule::horizontal(1).style(styles::divider(surface.on(p.sidebar_border))),
            status,
            nav_button(
                p,
                surface,
                Icon::Settings,
                Some("Settings"),
                in_settings,
                Some(self.settings_button()),
            )
        ];
        let sidebar = column![
            self.top_bar(
                true,
                container(self.sidebar_toggle(Icon::PanelClose)).align_right(Fill)
            ),
            scrollable(self.sidebar_details(sidebar_title_chars(width)))
                .style(styles::scrollbar(p))
                .height(Fill),
            container(bottom).padding(Padding {
                top: 0.0,
                right: 8.0,
                bottom: 8.0,
                left: 8.0,
            })
        ];
        // Talo's `.talo-sidebar[data-has-haze]::before`, under the sidebar's contents.
        let glow = haze_layer(
            self.shown_haze(self.sidebar_glow_key()),
            0.0,
            Message::SidebarResized,
        );
        container(iced::widget::stack![glow, sidebar])
            .id("sidebar")
            .width(width)
            .height(Fill)
            .into()
    }

    /// What a click on `Settings` does.
    fn settings_button(&self) -> Message {
        match self.screen {
            Screen::Settings => Message::CloseSettings,
            Screen::Chat => Message::OpenSettings,
        }
    }

    /// The threads by project, or the projects and the threads by section; their titles cut to
    /// `title_chars`. Over them, the filter and the view.
    fn sidebar_details(&self, title_chars: usize) -> Element<'_, Message> {
        let p = self.palette;
        let surface = self.sidebar_surface();
        // Talo's `New thread` button: `h-9 px-2 text-xs text-muted-foreground`, `MessageSquare`.
        let new_chat = button(
            row![
                icon(Icon::Chat, 16.0, p.muted_foreground),
                text(NEW_THREAD).size(12)
            ]
            .spacing(8)
            .height(Fill)
            .align_y(Center),
        )
        .width(Fill)
        .height(36)
        .padding([0, 8])
        .style(styles::list_item(p, surface, false))
        .on_press(Message::NewConversation);
        // Next to it, `By project`.
        let filter = self.filter_view(title_chars.saturating_sub(9));
        let filter = container(filter).width(Fill).clip(true);
        let line = row![filter, self.view_toggle()].spacing(4).align_y(Center);
        // By project each one has a `+`.
        let new_chat = (!self.by_project() || !self.has_plus())
            .then(|| column![space().height(6), new_chat].spacing(2));
        let threads = column![line, new_chat].spacing(2);
        let details = if self.by_project() {
            let projects = column![self.projects_heading(), self.tree_view(title_chars)];
            column![threads, space().height(16), projects]
        } else {
            let threads = threads.push(self.threads_view(title_chars));
            column![self.projects_view(title_chars), space().height(24), threads]
        };
        details
            .padding(Padding {
                top: 8.0,
                right: sidebar::SIDE,
                bottom: 4.0,
                left: sidebar::SIDE,
            })
            .into()
    }

    /// Behind the messages, over the picture: it is darker (lighter in light) there and not at its sides, so
    /// that the text is read on any picture.
    fn shade_view(&self) -> Element<'_, Message> {
        let shown = self.chat.is_some() && self.screen == Screen::Chat && self.has_haze();
        if !shown {
            return space().into();
        }
        let alpha = match self.mode {
            theme::Mode::Dark => haze::linear_alpha(SHADE),
            theme::Mode::Light => SHADE,
        };
        let shade = |alpha| iced::Color { a: alpha, ..self.palette.background };
        let width = CHAT_WIDTH + 2.0 * SHADE_SIDE;
        let side = SHADE_SIDE / width;
        // The middle of each side: without it the edge is seen.
        let fades = iced::gradient::Linear::new(iced::Degrees(90.0))
            .add_stop(0.0, shade(0.0))
            .add_stop(side * 0.5, shade(alpha * 0.35))
            .add_stop(side, shade(alpha))
            .add_stop(1.0 - side, shade(alpha))
            .add_stop(1.0 - side * 0.5, shade(alpha * 0.35))
            .add_stop(1.0, shade(0.0));
        let column = container(space()).width(Fill).max_width(width).height(Fill);
        let column = column.style(move |_| container::Style::default().background(fades));
        self.beside_card(container(column).center_x(Fill).height(Fill))
    }

    /// The top bar, the chat, Settings or the banners, then the terminal panel (Cmd+J).
    fn panel_view(&self) -> Element<'_, Message> {
        let p = self.palette;
        let banners: Vec<&str> = [&self.agent_error, &self.sidebar_error, &self.notice]
            .into_iter()
            .flatten()
            .map(String::as_str)
            .collect();
        let center: Element<'_, Message> = match (&self.error, &self.chat, &self.draft) {
            (Some(error), _, _) => centered(banner_view(p, error)).into(),
            (None, _, _) if self.screen == Screen::Settings => self.settings_view(),
            (None, Some(chat), _) => self.chat_view(chat, banners),
            (None, None, Some(_)) => self.draft_view(banners),
            (None, None, None) => centered(
                column(banners.into_iter().map(|banner| banner_view(p, banner))).spacing(12),
            )
            .into(),
        };
        let mut panel = column![
            self.panel_bar(),
            container(center)
                .padding(Padding {
                    top: 0.0,
                    right: CHAT_SIDE,
                    bottom: 16.0,
                    left: CHAT_SIDE,
                })
                .height(Fill)
        ];
        // The terminal under it: always there, so that it can also fold.
        let chat = self.error.is_none() && self.screen == Screen::Chat;
        let shown = chat && self.terminal_visible;
        let session = self.selected().and_then(|id| self.terminals.get(id));
        let dialog = session.filter(|_| shown).and_then(|session| paste_dialog::view(p, session));
        let terminal = session.map_or_else(|| column![], |session| {
            let mut terminal = column![].spacing(6);
            if session.is_closed() {
                terminal = terminal.push(text(TERMINAL_CLOSED).size(12).color(p.muted_foreground));
            }
            terminal = terminal.push(
                container(terminal_view(session).map(Message::Terminal))
                    .height(280)
                    .width(Fill),
            );
            column![
                rule::horizontal(1).style(styles::divider(styles::over(p.background, p.border))),
                container(terminal).padding([12, 18]),
            ]
        });
        panel = panel.push(motion::unfold(
            terminal,
            shown && session.is_some(),
            chat && self.moves(),
        ));
        paste_dialog::over(panel.into(), dialog)
    }

    /// The top bar over the chat: its title, and at the end what can be done with the thread; `Settings` over Settings.
    /// With the sidebar hidden, the button that shows it goes first.
    fn panel_bar(&self) -> Element<'_, Message> {
        let hidden = self.sidebar_width().is_none();
        let mut bar = row![].spacing(12).align_y(Center);
        if hidden {
            bar = bar.push(self.sidebar_toggle(Icon::PanelOpen));
        }
        let title = |title| {
            text(title)
                .size(14)
                .font(medium())
                .wrapping(text::Wrapping::None)
        };
        if self.screen == Screen::Settings {
            bar = bar.push(title("Settings"));
        } else if let Some(field) = self.title_view() {
            bar = bar.push(field);
        } else if let Some(chat) = &self.chat {
            bar = bar.push(container(title(&chat.conversation.title)).clip(true));
        }
        let mut bar = row![container(bar).width(Fill).clip(true)]
            .spacing(12)
            .align_y(Center);
        if self.screen == Screen::Chat && self.core.is_some() {
            if self.chat.is_some() {
                bar = bar.push(self.thread_actions());
            }
            let details = self.bar_button(
                "details-toggle",
                Icon::Details,
                "Details",
                self.details_shown_now(),
                Some(Message::Details(details::Event::Toggle)),
            );
            let buttons = (!self.side_panel_open()).then(|| self.panel_buttons());
            bar = bar.push(row![details, buttons].spacing(4));
        }
        container(self.top_bar(hidden, bar)).id("top-bar").into()
    }

    /// Talo's chat page: the messages in a centered column of [`CHAT_WIDTH`], and
    /// below them the banners (`banners`, then the chat's own error) over the message field.
    fn chat_view<'a>(&'a self, chat: &'a Chat, banners: Vec<&'a str>) -> Element<'a, Message> {
        let p = self.palette;
        let mut messages = column![].spacing(24);
        for (index, message) in chat.messages.iter().enumerate() {
            messages = messages.push(self.message_view(chat, index, message));
        }

        let mut bottom = column![].spacing(12);
        for banner in banners
            .into_iter()
            .chain(chat.error.as_deref())
            .chain(self.reading.link_error())
        {
            bottom = bottom.push(banner_view(p, banner));
        }
        bottom = bottom.extend(self.working_view(&chat.conversation.id));
        bottom = bottom.extend(self.request_view(chat));
        let born = chat.born().filter(|_| self.moves());
        bottom = bottom.push(self.field_without_place(born));
        column![
            self.scroll_view(&self.reading, motion::glide(
                self.beside_card(centered(container(messages).id("messages").padding(Padding {
                    top: 12.0,
                    right: 0.0,
                    bottom: 24.0,
                    left: 0.0,
                }))),
                motion::Way::Scroll(chat.sent_at().filter(|_| self.moves())),
            )),
            motion::glide(
                self.beside_card(centered(bottom)),
                motion::Way::To(self.field_place.clone(), born),
            ),
        ]
        .spacing(12)
        .into()
    }

    /// The empty thread, centered: the question, whose name opens the projects (without any, the folder
    /// picker), the banners, and the message field with the branch and the repository over it.
    fn draft_view<'a>(&'a self, banners: Vec<&'a str>) -> Element<'a, Message> {
        let p = self.palette;
        // Without projects there is nothing to choose from but the folders.
        let choose = if self.sidebar.projects.is_empty() {
            Message::PickRepository
        } else {
            Message::Projects(projects::Event::Toggle(projects::Control::Draft))
        };
        let place = self.draft_place();
        let question: Vec<text::Span<'a, Message>> = match place {
            Some(place) => vec![
                text::Span::new(format!("{QUESTION} in ")),
                text::Span::new(place).underline(true).link(choose.clone()),
                text::Span::new("?"),
            ],
            None => vec![text::Span::new(format!("{QUESTION}?"))],
        };
        let question = rich_text(question)
            .on_link_click(|message| message)
            .size(24)
            .font(medium())
            .wrapping(text::Wrapping::WordOrGlyph)
            .align_x(Center);
        let question: Element<'a, Message> = container(question).id("question").into();
        let question = match place {
            Some(_) => self.with_project_menu(projects::Control::Draft, question),
            None => question,
        };
        let mut content = column![
            question,
            space().height(8),
        ]
        .align_x(Center)
        .spacing(12);
        for banner in banners {
            content = content.push(banner_view(p, banner));
        }
        content = content.push(motion::glide(
            self.field_with_place(),
            motion::Way::From(self.field_place.clone()),
        ));
        self.beside_card(centered(content).center_y(Fill))
    }

    /// Talo's `settings-page.tsx`: `Appearance` and its `Haze background` section
    /// (choose / remove the image; with one, `Show in thread`, the two intensities and the preview),
    /// then Settings' message. Talo's `Translucent window` and `About Talo` are omitted.
    fn settings_view(&self) -> Element<'_, Message> {
        let p = self.palette;
        let preference = &self.chat_background;
        let small = |label| text(label).size(12).color(p.muted_foreground);
        let choose = button(
            text(if self.background_busy {
                "Adding image…"
            } else {
                "Choose image"
            })
            .size(12)
            .font(medium()),
        )
        .padding([8, 12])
        .style(styles::outline(p))
        .on_press_maybe((!self.background_busy).then_some(Message::PickBackground));
        let mut actions = row![choose].spacing(12).align_y(Center);
        let image = self.background_image();
        if image.is_some() {
            actions = actions.push(
                button(text("Remove image").size(12))
                    .padding(0)
                    .style(styles::ghost(p))
                    .on_press_maybe((!self.background_busy).then_some(Message::RemoveBackground)),
            );
        }
        let switch = |title, note, on, on_toggle: fn(bool) -> Message| {
            row![
                column![
                    text(title).size(14).font(medium()),
                    small(note).line_height(LineHeight::Absolute(Pixels(20.0))),
                ]
                .spacing(4)
                .width(Fill),
                iced::widget::toggler(on)
                    .size(18)
                    .on_toggle(on_toggle)
                    .style(styles::toggle(p)),
            ]
            .spacing(16)
            .align_y(Center)
        };
        let window = switch(
            "Translucent window",
            TRANSLUCENT_HINT,
            preference.translucent,
            Message::TranslucentWindow,
        );
        let mut section = column![
            switch(
                "Haze background",
                "Dissolve an image behind the thread while keeping content sharp.",
                preference.haze,
                Message::HazeBackground,
            ),
            space().height(16),
            actions,
        ];
        if self.has_haze() {
            let intensity = |label, opacity| {
                row![
                    small(label),
                    space::horizontal(),
                    text(format!("{}%", background::intensity(opacity)))
                        .size(12)
                        .color(p.muted_foreground)
                ]
            };
            let slider = |opacity, on_change: fn(u8) -> Message| {
                iced::widget::slider(0..=background::MAX_OPACITY, opacity, on_change)
                    .on_release(Message::OpacityReleased)
                    .style(styles::range(p))
            };
            let select = iced::widget::pick_list(
                background::Scope::ALL,
                Some(preference.scope),
                Message::BackgroundScope,
            )
            .text_size(12)
            .padding([8, 12])
            .style(styles::select(p))
            .menu_style(styles::select_menu(p));
            let (label, toggle) = if self.preview_conversation {
                ("Thread preview", "Show empty thread")
            } else {
                ("Empty thread preview", "Show thread")
            };
            // The same haze as the card's, at the preview's size and with its numbers.
            let mut preview = iced::widget::stack![haze_layer(
                self.shown_haze(self.preview_haze_key()),
                theme::RADIUS_XL - 1.0,
                Message::PreviewResized,
            )];
            preview = preview.push(
                container(text(label).size(12).color(p.foreground))
                    .padding(20)
                    .align_bottom(Fill)
                    .width(Fill),
            );
            section = section.extend([
                space().height(20).into(),
                small("Show in thread").into(),
                space().height(8).into(),
                select.into(),
                space().height(20).into(),
                intensity("Empty thread intensity", preference.empty_opacity).into(),
                space().height(8).into(),
                slider(preference.empty_opacity, Message::EmptyOpacity).into(),
                space().height(16).into(),
                intensity("Thread intensity", preference.session_opacity).into(),
                space().height(8).into(),
                slider(preference.session_opacity, Message::SessionOpacity).into(),
                space().height(20).into(),
                row![
                    small("Preview"),
                    space::horizontal(),
                    button(text(toggle).size(12))
                        .padding([4, 8])
                        .style(styles::outline(p))
                        .on_press(Message::TogglePreview)
                ]
                .align_y(Center)
                .into(),
                space().height(12).into(),
                container(preview)
                    .height(176)
                    .width(Fill)
                    .padding(1)
                    .style(styles::preview(p))
                    .into(),
            ]);
        }
        if let Some(error) = &self.settings_error {
            section = section.push(space().height(12)).push(
                text(error)
                    .size(12)
                    .color(p.destructive),
            );
        }
        // The levels of the agent of new threads; nothing to choose if it has none.
        let levels = self.core.as_ref().map(|core| core.agents().permission_levels(None));
        let permission = levels.filter(|levels| !levels.is_empty()).map(|levels| {
            let select = iced::widget::pick_list(
                levels,
                Some(preference.permission),
                Message::DefaultPermission,
            )
            .text_size(12)
            .padding([8, 12])
            .style(styles::select(p))
            .menu_style(styles::select_menu(p));
            let words = column![
                text(PERMISSION).size(14).font(medium()),
                small(preference.permission.description())
                    .line_height(LineHeight::Absolute(Pixels(20.0))),
                small(PERMISSION_HINT).line_height(LineHeight::Absolute(Pixels(20.0))),
            ];
            column![
                space().height(32),
                text("Agents").size(24).font(medium()),
                space().height(16),
                container(
                    row![words.spacing(4).width(Fill), select]
                        .spacing(16)
                        .align_y(Center)
                )
                .padding(20)
                .width(Fill)
                .style(styles::settings_card(p)),
            ]
        });
        let page = column![
            text("Appearance").size(24).font(medium()),
            space().height(8),
            text("Make Talo feel at home on your desktop.")
                .size(14)
                .color(p.muted_foreground),
            space().height(32),
            container(section)
                .padding(20)
                .width(Fill)
                .style(styles::settings_card(p)),
            space().height(16),
            container(window)
                .padding(20)
                .width(Fill)
                .style(styles::settings_card(p)),
        ]
        .push(permission)
        .padding([56, 32]);
        scrollable(centered(page))
            .style(styles::scrollbar(p))
            .height(Fill)
            .into()
    }

    /// A text of a reply as markdown; `item` is its place in its turn.
    fn prose_view<'a>(
        &'a self,
        chat: &Chat,
        message: usize,
        item: usize,
        items: &'a [markdown::Item],
    ) -> Element<'a, Message> {
        let prose = Prose {
            palette: self.palette,
            message,
            item,
            copied: self.reading_of(chat).copied(),
            blocks: Cell::new(0),
        };
        container(markdown::view_with(items, markdown_settings(self.palette), &prose))
            .id("reply")
            .width(Fill)
            .into()
    }

    /// One message: my bubble on the right, or a reply as markdown on the left, under who wrote it
    /// and with `Interrupted` below it when it applies.
    fn message_view<'a>(
        &'a self,
        chat: &'a Chat,
        index: usize,
        message: &'a ChatMessage,
    ) -> Element<'a, Message> {
        let p = self.palette;
        // A reply follows the message it answers.
        let sent = index.checked_sub(1).and_then(|sent| chat.entrance(sent));
        let sent = sent.filter(|_| self.moves());
        // While it waits for me, it does not work.
        let works = message.status == MessageStatus::Streaming
            && self.running.contains_key(&chat.conversation.id)
            && chat.waiting().next().is_none();
        let arrives = |after| sent.map(|sent| sent + after);
        let turn = chat.work.rows_of(&message.id);
        let work = turn.map(|turn| self.work_view(chat, index, turn));
        let body = work.unwrap_or_else(|| match chat.body(index) {
            Body::Bubble(content) => row![
                // The bubble takes 4 of 5 parts of the column at most, whatever its width.
                space().width(Length::FillPortion(1)),
                container(self.mine_view(chat, index, content))
                .align_right(Length::FillPortion(4)),
            ]
            .into(),
            Body::Markdown(items) => self.prose_view(chat, index, 0, items),
            Body::Plain(content) => text(content).size(14).line_height(BODY_LINE_HEIGHT).into(),
        });
        let body = if self.is_silent(chat, message) {
            let dots = motion::dots(p.muted_foreground, 14.0 * BODY_LINE, self.moves());
            container(motion::pop(dots, arrives(DOTS_AFTER))).id("silent").into()
        } else {
            body
        };
        let body = match chat.work.not_saved(&message.id) {
            Some(reason) => column![body, self.not_saved_view(reason)]
                .spacing(10)
                .into(),
            None => body,
        };
        let body = if matches!(message.role, MessageRole::Assistant) {
            column![motion::pop(self.writer_view(message, works), arrives(WRITER_AFTER)), body].spacing(8).into()
        } else {
            body
        };
        let label = status_label(message.status);
        let label = label.map(|label| text(label).size(12).color(p.muted_foreground));
        // A reply being written is not whole yet.
        let copies =
            message.status != MessageStatus::Streaming && !message.content.trim().is_empty();
        if label.is_none() && !copies {
            return body;
        }
        // The button has its place under the message, and is seen with the pointer on it.
        let give = (copies && matches!(message.role, MessageRole::Assistant))
            .then(|| self.give_button(&chat.conversation.id, &message.content))
            .flatten();
        let footer = container(row![label, give].spacing(8).align_y(Center)).height(FOOTER).align_y(Center);
        let whole = column![body, footer].spacing(4);
        if !copies {
            return whole.into();
        }
        let copy = copy_button(p, CopyKey::Message(index), self.reading_of(chat).copied(), || {
            message.content.clone()
        });
        iced::widget::hover(whole, container(copy).align_right(Fill).align_bottom(Fill))
    }

    /// What I said, in its bubble, under its images; it flies whole from the field.
    fn mine_view<'a>(&self, chat: &'a Chat, index: usize, content: &'a str) -> Element<'a, Message> {
        let p = self.palette;
        let start = chat.entrance(index).filter(|_| self.moves());
        let said = container(text(content).size(14).line_height(BODY_LINE_HEIGHT)).padding(12);
        let Some(pictures) = self.pictures_view(chat, index) else {
            let said = motion::entrance(said, styles::bubble(p), start);
            return container(said).id("bubble").into();
        };
        let said = said.id("bubble").style(|_| styles::bubble(p));
        let whole = column![pictures, said].spacing(6).align_x(iced::Right);
        motion::entrance(whole, container::Style::default(), start)
    }

    /// A card with the field on top (2 lines, up to 208 px, then it scrolls) and, below, the permission
    /// level on the left and on the right the model and the round send button, which is a red stop button while the reply runs.
    fn composer_view(&self) -> Element<'_, Message> {
        let start = row![self.attach_button(), self.level_view()].spacing(8).align_y(Center);
        self.field_view(Field {
            content: &self.composer,
            ids: [FIELD, "composer", "composer-field", "composer-action"],
            placeholder: PLACEHOLDER,
            lines: 2.0,
            haze: self.has_haze(),
            enabled: self.composer_enabled(),
            action: self.composer_action(),
            creating: self.creating.is_some() && self.chat.is_none(),
            sent: self.chat.as_ref().and_then(Chat::sent_at),
            attaches: true,
            above: Some(self.attached_view()),
            controls: [Some(start.into()), self.model_view()],
        })
    }

    fn field_view<'a>(&self, view: Field<'a>) -> Element<'a, Message> {
        let p = self.palette;
        // `.haze-pane[data-has-haze] .chat-composer`: `background` at 18 % (dark) or 72 %
        // (light) over the haze; in dark, as an opacity for iced's linear blending.
        let haze = view.haze;
        let [field_id, card_id, place_id, action_id] = view.ids;
        let [start, end] = view.controls;
        let composer_haze_fill = if self.mode == theme::Mode::Dark {
            haze::linear_alpha(0.18)
        } else {
            0.72
        };
        let mut field = iced::widget::text_editor(view.content)
            .id(field_id)
            .placeholder(view.placeholder)
            .size(14)
            .line_height(BODY_LINE_HEIGHT)
            .padding(0)
            .min_height(view.lines * 14.0 * BODY_LINE)
            .max_height(208)
            .style(styles::composer(p, haze))
            .key_binding(if view.attaches { composer_binding } else { text_binding });
        if view.enabled {
            field = field.on_action(Message::Edit);
        }
        // The stop glyph fills 20 of its icon's 24 units: a square of 8 px.
        let (glyph, size, color, on_press) = match view.action {
            ComposerAction::Stop => (Icon::Stop, 9.6, iced::Color::WHITE, Some(Message::Stop)),
            ComposerAction::Send { enabled } => (
                Icon::ArrowUp,
                16.0,
                p.background,
                enabled.then_some(Message::Send),
            ),
        };
        // The first message waits for its conversation.
        let glyph = if view.creating {
            ring::spinner(size, color, self.moves())
        } else {
            // `Stop` takes the place of the arrow.
            let sent = view.sent.filter(|_| self.moves() && glyph == Icon::Stop);
            motion::pop(icon(glyph, size, color), sent)
        };
        let circle = container(glyph).center(32);
        let action = if view.action == ComposerAction::Stop {
            button(circle).style(styles::stop(p))
        } else {
            button(circle).style(styles::send(p))
        };
        let action = container(action.padding(0).on_press_maybe(on_press)).id(action_id);
        let field = container(field_keys::message_field(field)).id(place_id);
        let controls = row![start, space::horizontal(), end, action].spacing(8).align_y(Center);
        container(column![view.above, column![field, controls].spacing(8)])
            .id(card_id)
            .padding(12)
            .width(Fill)
            .style(styles::composer_card(p, haze.then_some(composer_haze_fill)))
            .into()
    }

    /// What the round button of the message field does now: stop the running reply, or send
    /// (enabled with text, when [`can_send`](Self::can_send)).
    pub fn composer_action(&self) -> ComposerAction {
        if self.is_running() {
            ComposerAction::Stop
        } else {
            ComposerAction::Send {
                enabled: self.can_send() && self.has_text(),
            }
        }
    }

    /// The draft, if it is shown (no conversation is open).
    pub fn draft(&self) -> Option<&Draft> {
        self.draft.as_ref().filter(|_| self.chat.is_none())
    }

    /// What the empty thread asks: `What do you want to work on in <project>?`, or the repo's folder
    /// if it is of none; `None` without a draft.
    pub fn question(&self) -> Option<String> {
        self.draft().map(|_| match self.draft_place() {
            Some(place) => format!("{QUESTION} in {place}?"),
            None => format!("{QUESTION}?"),
        })
    }

    /// Where the empty thread will be.
    fn draft_place(&self) -> Option<&str> {
        let repository = || self.draft()?.repository.as_ref().map(DraftRepository::name);
        let project = self.draft_project().map(|project| project.name.as_str());
        project.or_else(repository)
    }

    /// The draft's repository control: [`CHOOSE_REPOSITORY`], or the repo as `~/path · branch`.
    pub fn repository_label(&self) -> Option<String> {
        self.draft().map(|draft| match &draft.repository {
            Some(repo) => repository_label(&repo.path, repo.branch()),
            None => CHOOSE_REPOSITORY.to_owned(),
        })
    }

    /// Project that receives the next new conversation (`None`: no project).
    pub fn selected_project(&self) -> Option<&str> {
        self.selected_project.as_deref()
    }

    /// Banner for a folder that is not a repo (talo-core's error) or a conversation that could
    /// not be created (`Could not create the thread: <error>`).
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

    /// Whether the message field takes input: a conversation or a draft is open and the agent is
    /// available. It stays enabled while a run is in progress, so Esc in the field reaches `Stop`
    /// (an iced `text_editor` without `on_action` ignores every key) and the next message can be
    /// typed; [`can_send`](Self::can_send) still blocks sending it.
    pub fn composer_enabled(&self) -> bool {
        self.core.is_some()
            && self.agent_error.is_none()
            && (self.chat.is_some() || self.draft.is_some())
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

    /// Whether the message field has something to send: only spaces count as empty.
    fn has_text(&self) -> bool {
        !self.composer.text().trim().is_empty()
    }

    /// Whether a time on screen advances every second: only while agents run.
    pub fn ticks(&self) -> bool {
        !self.running.is_empty()
    }

    /// How long the run of a conversation has taken; `None` without one.
    pub fn elapsed(&self, conversation_id: &str) -> Option<Duration> {
        let run = self.running.get(conversation_id)?;
        Some(self.now.duration_since(run.started).unwrap_or_default())
    }

    /// Whether the open conversation has a run in progress.
    pub fn is_running(&self) -> bool {
        self.selected()
            .is_some_and(|id| self.running.contains_key(id))
    }

    /// Whether a message can be sent now: its images are read and the agent sees them, the app does not ask about closing, the agent is
    /// available, and a conversation is open, not running and with its messages loaded, or a draft is open and its conversation is not
    /// being created.
    pub fn can_send(&self) -> bool {
        self.core.is_some()
            && self.close.is_none()
            && self.agent_error.is_none()
            && self.images_ready()
            && !self.is_switching()
            && match (&self.chat, &self.draft) {
                (Some(chat), _) => {
                    !self.is_running() && !self.loading.contains_key(&chat.conversation.id)
                }
                (None, Some(_)) => self.creating.is_none(),
                (None, None) => false,
            }
    }

    /// The `<agent> is not available: <reason>` banner, if shown.
    pub fn agent_error(&self) -> Option<&str> {
        self.agent_error.as_deref()
    }

    /// The color of the agent's status dot: `approval` when any chat waits for my permission,
    /// `question` when it does for another answer, `done` when
    /// the agent is ready, `failed` when it cannot be used.
    pub fn agent_dot(&self) -> iced::Color {
        let p = self.palette;
        let chats = self.chat.iter().chain(self.background.values());
        let waiting: Vec<_> = chats.flat_map(Chat::waiting).collect();
        if waiting
            .iter()
            .any(|event| matches!(event, AgentEvent::Approval { .. }))
        {
            return p.approval;
        }
        if !waiting.is_empty() {
            return p.question;
        }
        match self.agent_state() {
            "ready" => p.done,
            "error" => p.failed,
            _ => p.muted_foreground,
        }
    }

    /// The sidebar's width now, `None` while it is hidden: the one being dragged or the saved one,
    /// within what the window allows.
    pub fn sidebar_width(&self) -> Option<f32> {
        let preference = &self.chat_background;
        let width = self
            .sidebar_drag
            .flatten()
            .unwrap_or(f32::from(preference.sidebar_width));
        preference
            .sidebar_visible
            .then(|| self.sidebar_fit(width))
    }

    /// `width` from 208 px to what leaves [`MAIN_MIN`] for the chat; 208 wins in a small window.
    fn sidebar_fit(&self, width: f32) -> f32 {
        let least = f32::from(background::SIDEBAR_MIN);
        width
            .min(self.window_size.width - MAIN_MIN)
            .max(least)
            .round()
    }

    pub fn window_size(&self) -> iced::Size {
        self.window_size
    }

    /// The sidebar's status line, `<agent> · <state>`: `checking` until the startup check
    /// answers, then `ready`, or `error` when the `<agent> is not available` banner shows.
    pub fn agent_label(&self) -> String {
        let name = self.core.as_ref().map_or("Claude", |core| core.agents().name());
        format!("{name} · {}", self.agent_state())
    }

    /// What the bottom of the sidebar says of the agent: nothing when it is ready or has just started.
    pub fn agent_note(&self) -> Option<String> {
        let ready = self.agent_state() == "ready";
        let starting = !self.agent_checked && !self.agent_slow;
        (!ready && !starting).then(|| self.agent_label())
    }

    fn agent_state(&self) -> &'static str {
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

    /// What the chat side of the window shows; `Settings` is highlighted in the sidebar while it is open.
    pub fn screen(&self) -> Screen {
        self.screen
    }

    /// The chat background preference, as stored.
    pub fn chat_background(&self) -> &background::Preference {
        &self.chat_background
    }

    /// The saved background image, unless it was not found. It is drawn only while
    /// `Haze background` is on.
    pub fn background_image(&self) -> Option<&str> {
        self.chat_background
            .image_path
            .as_deref()
            .filter(|_| !self.background_missing)
    }

    /// The image the haze is made of: none while `Haze background` is off.
    fn haze_path(&self) -> Option<&str> {
        self.background_image()
            .filter(|_| self.chat_background.haze)
    }

    /// Settings' message, if any ([`background::MISSING`], [`background::load_error`],
    /// [`background::NOT_SAVED`]).
    pub fn settings_error(&self) -> Option<&str> {
        self.settings_error.as_deref()
    }

    /// The file picker is open or the picked image is loading.
    pub fn background_busy(&self) -> bool {
        self.background_busy
    }

    /// The app writing `preferences.json` with `writer` instead of [`background::save`].
    pub fn with_preference_writer(mut self, writer: background::Writer) -> Self {
        self.preference_writer = writer;
        self
    }

    /// The haze the chat side wants now: none without an image, a size or a scale factor,
    /// or with scope `empty` in a chat with messages. In a chat with messages it is the session
    /// variant, with the transcript gradient while the chat page is shown.
    pub fn haze_key(&self) -> Option<haze::Key> {
        self.card_haze_key(self.session_empty())
    }

    /// The one that the first message sent, or a new draft, turns it into: rendered before, so that
    /// the card changes at once.
    fn next_haze_key(&self) -> Option<haze::Key> {
        if self.screen != Screen::Chat {
            return None;
        }
        self.card_haze_key(!self.session_empty())
    }

    fn card_haze_key(&self, session_empty: bool) -> Option<haze::Key> {
        let image = self.haze_path()?;
        let transcript = self.screen == Screen::Chat && !session_empty;
        let layer = haze::layer(&self.chat_background, true, session_empty, transcript)?;
        haze::Key::new(
            image,
            haze::Target::Card,
            self.card_size?,
            self.scale_factor?,
            layer,
            self.palette.background,
            self.mode == theme::Mode::Dark,
        )
    }

    /// The card's haze for [`App::haze_key`], once rendered.
    pub fn haze_image(&self) -> Option<&iced::widget::image::Handle> {
        self.cached(&self.haze_key()?)
    }

    /// How many hazes were rendered so far.
    pub fn haze_renders(&self) -> usize {
        self.haze_renders
    }

    /// The haze the Settings preview wants: its empty or conversation variant
    /// (`Show conversation`), without the transcript gradient (no chat page in it).
    pub fn preview_haze_key(&self) -> Option<haze::Key> {
        if self.screen != Screen::Settings {
            return None;
        }
        let image = self.haze_path()?;
        let layer = haze::layer(&self.chat_background, true, !self.preview_conversation, false)?;
        haze::Key::new(
            image,
            haze::Target::Preview,
            self.preview_size?,
            self.scale_factor?,
            layer,
            self.palette.background,
            self.mode == theme::Mode::Dark,
        )
    }

    /// What the card draws: its haze, or while it renders the previous one of that variant.
    pub fn card_haze_shown(&self) -> Option<&iced::widget::image::Handle> {
        self.shown_haze(self.haze_key())
    }

    /// What the preview draws, as [`App::card_haze_shown`].
    pub fn preview_haze_shown(&self) -> Option<&iced::widget::image::Handle> {
        self.shown_haze(self.preview_haze_key())
    }

    /// The haze is on and there is a background image (whatever the scope and the chat).
    /// It turns on the sidebar glow and the translucent composer.
    pub fn has_haze(&self) -> bool {
        self.haze_path().is_some()
    }

    /// The sidebar glow wanted now: with an image, at the sidebar's size, always at the
    /// empty-chat opacity; over the glass it keeps its alpha.
    pub fn sidebar_glow_key(&self) -> Option<haze::Key> {
        let image = self.haze_path()?;
        let surface = self.sidebar_surface();
        let mut key = haze::Key::new(
            image,
            haze::Target::Sidebar,
            self.sidebar_size?,
            self.scale_factor?,
            haze::Layer {
                session: false,
                transcript: false,
                opacity: self.chat_background.empty_opacity,
            },
            surface.color,
            self.mode == theme::Mode::Dark,
        )?;
        key.translucent = self.backdrop == glass::Backdrop::Glass;
        Some(key)
    }

    /// The sidebar glow for [`App::sidebar_glow_key`], once rendered.
    pub fn sidebar_glow_image(&self) -> Option<&iced::widget::image::Handle> {
        self.cached(&self.sidebar_glow_key()?)
    }

    /// The window asked to close and nothing is left to write: the app exits.
    pub fn exiting(&self) -> bool {
        self.exiting
    }

    /// The preview's haze for [`App::preview_haze_key`], once rendered.
    pub fn preview_haze_image(&self) -> Option<&iced::widget::image::Handle> {
        self.cached(&self.preview_haze_key()?)
    }

    /// The Settings preview shows a conversation (else an empty chat).
    pub fn preview_conversation(&self) -> bool {
        self.preview_conversation
    }
}

/// Shown above a terminal whose shell exited.
pub const TERMINAL_CLOSED: &str = "The terminal ended. Press Cmd+J twice to open another.";

/// While the sidebar's edge is grabbed: the mouse's moves and its release, wherever it is.
pub fn drag_event(
    event: iced::Event,
    _status: iced::event::Status,
    _window: iced::window::Id,
) -> Option<Message> {
    match event {
        iced::Event::Mouse(iced::mouse::Event::CursorMoved { position }) => {
            Some(Message::SidebarDragged(position.x))
        }
        iced::Event::Mouse(iced::mouse::Event::ButtonReleased(iced::mouse::Button::Left)) => {
            Some(Message::SidebarReleased)
        }
        _ => None,
    }
}

/// Window shortcuts, for the keys that the [`menu`] did not take: Cmd+N opens a new draft, Cmd+J
/// shows or hides the terminal, Cmd+O adds a project, Cmd+B hides the sidebar, Cmd+Option+B the side panel, Cmd+D shows the diff, Cmd+, Settings, Cmd+Shift+S settles the open thread, Cmd+Shift+P pins it and Cmd+Shift+M opens its models (not on key repeat); Esc is [`Message::Escape`].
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
    // Held, it repeats: the first one closed something, and the next would stop the agent.
    let escape = matches!(key, keyboard::Key::Named(key::Named::Escape));
    (escape && !repeat).then_some(Message::Escape)
}

/// Cmd+N, Cmd+J, Cmd+O, Cmd+B, Cmd+D and Cmd+, with Option Cmd+B, and with Shift Cmd+S, Cmd+P and Cmd+M, by the key's latin letter so they work on any
/// keyboard layout (as iced does for Cmd+C).
fn command_shortcut(
    key: &keyboard::Key,
    physical_key: key::Physical,
    modifiers: keyboard::Modifiers,
) -> Option<Message> {
    use keyboard::Modifiers;
    // With Shift the letter may come in upper case.
    let key = key.to_latin(physical_key)?.to_ascii_lowercase();
    if modifiers == Modifiers::COMMAND {
        match key {
            'n' => Some(Message::NewConversation),
            'j' => Some(Message::ToggleTerminal),
            'o' => Some(Message::Projects(projects::Event::Add)),
            'b' => Some(Message::ToggleSidebar),
            ',' => Some(Message::ToggleSettings),
            'd' => Some(Message::SidePanel(side_panel::Event::ToggleDiff)),
            _ => None,
        }
    } else if modifiers == Modifiers::COMMAND | Modifiers::ALT {
        (key == 'b').then_some(Message::SidePanel(side_panel::Event::Toggle))
    } else if modifiers == Modifiers::COMMAND | Modifiers::SHIFT {
        match key {
            's' => Some(Message::Organize(organize::Event::SettleOpen)),
            'p' => Some(Message::Organize(organize::Event::PinOpen)),
            'm' => Some(Message::Choices(choices::Event::Toggle(choices::Control::Model))),
            _ => None,
        }
    } else {
        None
    }
}

/// As [`text_binding`], and Cmd+V attaches the images in the clipboard, if it has some.
pub fn composer_binding(press: KeyPress) -> Option<Binding<Message>> {
    let pastes = matches!(press.status, text_editor::Status::Focused { .. })
        && press.modifiers == keyboard::Modifiers::COMMAND
        && press.key.to_latin(press.physical_key) == Some('v');
    if pastes && !pasteboard::images().is_empty() {
        return Some(Binding::Custom(Message::Attach(attachments::Event::Paste)));
    }
    text_binding(press)
}

/// Key bindings of the message field: Enter sends, Shift+Enter breaks the line (the default
/// binding), Esc is [`Message::Escape`], Cmd+N opens a new draft, Cmd+J the terminal, Cmd+B the sidebar
/// (every [`command_shortcut`]).
fn text_binding(press: KeyPress) -> Option<Binding<Message>> {
    if matches!(press.status, text_editor::Status::Focused { .. }) {
        if let Some(message) = command_shortcut(&press.key, press.physical_key, press.modifiers) {
            return Some(Binding::Custom(message));
        }
        match press.key.as_ref() {
            keyboard::Key::Named(key::Named::Enter) if !press.modifiers.shift() => {
                return Some(Binding::Custom(Message::Send));
            }
            keyboard::Key::Named(key::Named::Escape) => {
                return Some(Binding::Custom(Message::Escape));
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
    (content, images): (String, Vec<Image>),
    model: Option<AgentModelChoice>,
    permission: PermissionLevel,
    directory: Option<String>,
) -> impl iced::futures::Stream<Item = Message> {
    iced::stream::channel(100, async move |mut output: mpsc::Sender<Message>| {
        let (events, mut received) = mpsc::unbounded();
        let id = conversation_id.clone();
        let send = async move {
            if let Some(path) = directory
                .as_deref()
                .filter(|path| !Path::new(path).is_dir())
            {
                return Err(AppError::new(
                    "validation",
                    format!(
                        "the project folder is not available: {}",
                        repository_label(path, None)
                    ),
                ));
            }
            // What is on screen counts, whatever is stored yet.
            let context = PromptContext {
                directory,
                images,
                permission: Some(permission),
                ..PromptContext::default()
            };
            core.agents()
                .send_with_context(id, content, model, Some(context), move |update| {
                    let _ = events.unbounded_send(Message::Agent(update));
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

/// Decodes the picked image off the UI thread, to reject one that cannot be read, then copies it
/// with `Core::save_chat_background`; the stored path, or `Could not load the background image:
/// <error>` for either step.
async fn add_background(core: Core, source: PathBuf) -> Result<String, String> {
    let path = source.clone();
    off_thread(move || background::check_image(&path))
        .await
        .unwrap_or_else(|| Err("decoder stopped".into()))
        .map_err(background::load_error)?;
    core.save_chat_background(source)
        .await
        .map_err(background::load_error)
}

/// A haze layer filling its box: the rendered haze (stretched while a new size renders), or
/// nothing; its sensor reports the box's size to `on_resize` (only when it changes).
fn haze_layer<'a>(
    handle: Option<&iced::widget::image::Handle>,
    radius: f32,
    on_resize: fn(iced::Size) -> Message,
) -> Element<'a, Message> {
    let content: Element<'a, Message> = match handle {
        Some(handle) => iced::widget::image(handle.clone())
            .content_fit(iced::ContentFit::Fill)
            .border_radius(radius)
            .width(Fill)
            .height(Fill)
            .into(),
        None => space().width(Fill).height(Fill).into(),
    };
    iced::widget::sensor(content).on_resize(on_resize).into()
}

/// Runs blocking `work` on its own thread, so the UI thread never waits for it; `None` if it
/// panicked.
async fn off_thread<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> Option<T> {
    let (sender, receiver) = iced::futures::channel::oneshot::channel();
    std::thread::spawn(move || {
        let _ = sender.send(work());
    });
    receiver.await.ok()
}

/// Decodes the background image for the haze, reduced to [`HAZE_SOURCE_MAX`] on its longest
/// side.
fn decode_haze(path: &Path) -> Result<Arc<image::RgbImage>, String> {
    let image = image::ImageReader::open(path)
        .map_err(|error| error.to_string())?
        .with_guessed_format()
        .map_err(|error| error.to_string())?
        .decode()
        .map_err(|error| error.to_string())?
        .to_rgb8();
    let (width, height) = image.dimensions();
    let longest = width.max(height);
    if longest <= HAZE_SOURCE_MAX {
        return Ok(Arc::new(image));
    }
    let scale = HAZE_SOURCE_MAX as f32 / longest as f32;
    let size = |side: u32| ((side as f32 * scale).round() as u32).max(1);
    Ok(Arc::new(image::imageops::thumbnail(
        &image,
        size(width),
        size(height),
    )))
}

/// Banner text when the agent is not available, from `agents().status()`.
///
/// [`agent_status`], and before it that it takes long, if it does.
fn check_agent_status(core: Core) -> impl Stream<Item = Message> {
    iced::stream::channel(2, async move |mut output: mpsc::Sender<Message>| {
        let status = pin!(agent_status(core));
        let slow = pin!(talo_core::worktrees::pause(AGENT_SLOW));
        let status = match select(status, slow).await {
            Either::Left((status, _)) => status,
            Either::Right(((), status)) => {
                let _ = output.send(Message::AgentSlow).await;
                status.await
            }
        };
        let _ = output.send(Message::AgentStatus(status)).await;
    })
}

/// `status()` only reports. When it says the agent is not installed without a reason (OpenCode),
/// `models()` asks talo-core for it (it starts nothing when the binary is missing). An installed
/// but stopped OpenCode is started by talo-core on first send.
async fn agent_status(core: Core) -> Option<String> {
    let agents = core.agents();
    let reason = match agents.status().await {
        Err(error) => error.to_string(),
        Ok(info) => match info.problem {
            Some(problem) => problem,
            None if !info.available && !info.installed => agents.models().await.err()?.to_string(),
            None => return None,
        },
    };
    Some(format!("{} is not available: {reason}", agents.name()))
}

/// Header line under the title: the repo (with `~` for `$HOME`) and the branch, e.g.
/// `~/dev/api · main`. `None` without a repo.
pub fn location(conversation: &Conversation) -> Option<String> {
    let path = conversation.repository_path.as_deref()?;
    Some(repository_label(path, conversation.branch.as_deref()))
}

/// A repo as shown in a header or the draft's repository control: its path with `~` for
/// `$HOME`, and the branch when there is one, e.g. `~/dev/api · main`.
pub fn repository_label(path: &str, branch: Option<&str>) -> String {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let shown = match home
        .as_deref()
        .and_then(|home| Path::new(path).strip_prefix(home).ok())
    {
        Some(rest) if rest.as_os_str().is_empty() => "~".to_owned(),
        Some(rest) => format!("~/{}", rest.display()),
        None => path.to_owned(),
    };
    match branch {
        Some(branch) => format!("{shown} · {branch}"),
        None => shown,
    }
}

/// Label shown below a message: `Interrupted` for an interrupted message.
pub fn status_label(status: MessageStatus) -> Option<&'static str> {
    match status {
        MessageStatus::Interrupted => Some("Interrupted"),
        MessageStatus::Completed | MessageStatus::Streaming | MessageStatus::Failed => None,
    }
}

/// The window's size when it opens.
pub const WINDOW_SIZE: iced::Size = iced::Size::new(1100.0, 700.0);

/// The smallest it can be made: the narrowest sidebar and the least the chat keeps.
pub const WINDOW_MIN: iced::Size =
    iced::Size::new(background::SIDEBAR_MIN as f32 + MAIN_MIN, 560.0);

/// How the window opens, over `backdrop`.
pub fn window_settings(backdrop: glass::Backdrop) -> iced::window::Settings {
    iced::window::Settings {
        size: WINDOW_SIZE,
        min_size: Some(WINDOW_MIN),
        transparent: backdrop == glass::Backdrop::Glass,
        // Closing waits for a pending preference write (`Message::CloseRequested`).
        exit_on_close_request: false,
        platform_specific: title_bar::settings(),
        ..iced::window::Settings::default()
    }
}

/// The least the chat keeps when the sidebar grows.
const MAIN_MIN: f32 = 640.0;

/// The strip over the sidebar's edge where it is grabbed.
const EDGE_GRIP: f32 = 9.0;

/// Height of the bar at the top of the window, shared with the macOS window buttons.
pub const TOP_BAR: f32 = 52.0;

/// Where the top bar's content starts after the window buttons (macOS draws them over it).
const WINDOW_BUTTONS: f32 = if cfg!(target_os = "macos") { 80.0 } else { 12.0 };

/// Settings' permission level, and its note.
pub const PERMISSION: &str = "Default permission level";
pub const PERMISSION_HINT: &str = "For threads you start from now on.";

/// Settings' note on `Translucent window`.
pub const TRANSLUCENT_HINT: &str = "Applies after restarting Talo";

/// Characters of a sidebar title (project, conversation, branch) before it is cut with `…`: what
/// fits in a sidebar of `width`.
pub fn sidebar_title_chars(width: f32) -> usize {
    ((width - 70.0) / 6.2) as usize
}

/// `text` cut to `max_chars` characters (not bytes), the last one `…`; unchanged if it fits.
/// iced 0.14 text has no ellipsis, so the sidebar cuts by characters.
pub fn truncate(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_owned();
    }
    let kept: String = text.chars().take(max_chars.saturating_sub(1)).collect();
    format!("{}…", kept.trim_end())
}

/// The message of a click on a project row: it selects that project for new chats, or no project
/// when it was already selected (there is no header for the ones without a project).
pub fn project_click(project_id: &str, selected_project: Option<&str>) -> Message {
    Message::SelectProject((selected_project != Some(project_id)).then(|| project_id.to_owned()))
}

fn semibold() -> font::Font {
    font::Font {
        weight: font::Weight::Semibold,
        ..font::Font::DEFAULT
    }
}

fn medium() -> font::Font {
    font::Font {
        weight: font::Weight::Medium,
        ..font::Font::DEFAULT
    }
}

/// `Settings` or the sidebar button: 32 pt high, icon then label; without a label a 32 pt square.
fn nav_button<'a>(
    p: &'static theme::Palette,
    surface: styles::Surface,
    kind: Icon,
    label: Option<&'a str>,
    active: bool,
    on_press: Option<Message>,
) -> Element<'a, Message> {
    let color = if active {
        p.sidebar_foreground
    } else {
        p.muted_foreground
    };
    let mut content = row![icon(kind, 14.0, color)]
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
        .style(styles::nav_item(p, surface, active))
        .on_press_maybe(on_press)
        .into()
}

/// Max width of the message column and of the message field.
pub const CHAT_WIDTH: f32 = 736.0;
/// At its sides, at least.
const CHAT_SIDE: f32 = 24.0;

/// How dark the picture is behind the messages, and in how much it fades at their sides.
const SHADE: f32 = 0.5;
const SHADE_SIDE: f32 = 140.0;

/// What goes under a message: its status and its `Copy`.
const FOOTER: f32 = 20.0;

/// Line height of the 14 px body text, in messages and in the message field.
const BODY_LINE: f32 = 1.625;
const BODY_LINE_HEIGHT: LineHeight = LineHeight::Relative(BODY_LINE);

/// How a message is drawn: my messages as a bubble on the right; the rest as prose (markdown)
/// on the left, without a bubble.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MessageLayout {
    Bubble,
    Prose,
}

pub fn message_layout(role: MessageRole) -> MessageLayout {
    match role {
        MessageRole::User => MessageLayout::Bubble,
        MessageRole::Assistant | MessageRole::System | MessageRole::Tool => MessageLayout::Prose,
    }
}

/// The round button of the message field.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ComposerAction {
    /// The up arrow: sends (Enter), when `enabled`.
    Send { enabled: bool },
    /// The square, while the reply runs: stops it (the button, or Esc with an empty field).
    Stop,
}

/// `content` centered in the panel, at most [`CHAT_WIDTH`] wide.
fn centered<'a>(content: impl Into<Element<'a, Message>>) -> container::Container<'a, Message> {
    container(container(content).width(Fill).max_width(CHAT_WIDTH)).center_x(Fill)
}

/// Markdown of the replies, after Talo's `.chat-prose`: 14 px text, 12 px between blocks, inline
/// code in monospace on `muted`, code blocks in 13 px monospace.
pub fn markdown_settings(p: &'static theme::Palette) -> markdown::Settings {
    let mut settings = markdown::Settings::with_text_size(
        14,
        markdown::Style {
            font: font::Font::DEFAULT,
            inline_code_highlight: markdown::Highlight {
                background: p.muted.into(),
                border: border::rounded(4),
            },
            inline_code_padding: Padding {
                top: 1.0,
                right: 4.0,
                bottom: 1.0,
                left: 4.0,
            },
            inline_code_color: p.foreground,
            inline_code_font: font::Font::MONOSPACE,
            code_block_font: font::Font::MONOSPACE,
            link_color: p.link,
        },
    );
    settings.code_size = Pixels(13.0);
    settings.spacing = Pixels(12.0);
    settings
}

/// Draws a reply's markdown with Talo's paragraphs (a line height of 1.625) and code blocks (a card with
/// the language on top, `Code` without one).
struct Prose {
    palette: &'static theme::Palette,
    /// The message drawn, the place of this text in its turn, and how many of its code blocks are
    /// drawn already: they come in order.
    message: usize,
    item: usize,
    blocks: Cell<usize>,
    copied: Option<CopyKey>,
}

impl<'a> markdown::Viewer<'a, Message> for Prose {
    fn on_link_click(url: markdown::Uri) -> Message {
        Message::Link(url)
    }

    fn paragraph(
        &self,
        settings: markdown::Settings,
        text: &markdown::Text,
    ) -> Element<'a, Message> {
        rich_text(fonts::spans(text, settings.style))
            .size(settings.text_size)
            .line_height(BODY_LINE_HEIGHT)
            .on_link_click(Self::on_link_click)
            .into()
    }

    /// As iced draws it.
    fn heading(
        &self,
        settings: markdown::Settings,
        level: &'a markdown::HeadingLevel,
        text: &'a markdown::Text,
        index: usize,
    ) -> Element<'a, Message> {
        let size = match level {
            markdown::HeadingLevel::H1 => settings.h1_size,
            markdown::HeadingLevel::H2 => settings.h2_size,
            markdown::HeadingLevel::H3 => settings.h3_size,
            markdown::HeadingLevel::H4 => settings.h4_size,
            markdown::HeadingLevel::H5 => settings.h5_size,
            markdown::HeadingLevel::H6 => settings.h6_size,
        };
        let above = if index > 0 { settings.text_size.0 / 2.0 } else { 0.0 };
        let heading = rich_text(fonts::spans(text, settings.style))
            .size(size)
            .on_link_click(Self::on_link_click);
        container(heading)
            .padding(Padding::ZERO.top(above))
            .into()
    }

    fn code_block(
        &self,
        settings: markdown::Settings,
        language: Option<&'a str>,
        code: &'a str,
        lines: &'a [markdown::Text],
    ) -> Element<'a, Message> {
        let p = self.palette;
        let key = CopyKey::Code {
            message: self.message,
            item: self.item,
            block: self.blocks.replace(self.blocks.get() + 1),
        };
        let copy = copy_button(p, key, self.copied, || block_code(code).to_owned());
        let code = column(lines.iter().map(|line| {
            rich_text(line.spans(settings.style))
                .font(settings.style.code_block_font)
                .size(settings.code_size)
                .line_height(LineHeight::Relative(1.6))
                .into()
        }));
        container(column![
            container(
                row![
                    text(language.unwrap_or("Code"))
                        .size(11)
                        .color(p.muted_foreground),
                    space::horizontal(),
                    copy
                ]
                .align_y(Center)
            )
            .padding(Padding {
                top: 4.0,
                right: 8.0,
                bottom: 4.0,
                left: 12.0,
            }),
            container(code).padding(Padding {
                top: 4.0,
                right: 12.0,
                bottom: 12.0,
                left: 12.0,
            }),
        ])
        .width(Fill)
        .style(styles::code_block(p))
        .into()
    }
}

/// An error or notice: Talo's translucent `destructive` card.
fn banner_view<'a>(p: &'static theme::Palette, message: &'a str) -> Element<'a, Message> {
    container(text(message).size(14))
        .padding([8, 12])
        .width(Fill)
        .style(styles::banner(p))
        .into()
}

/// Loads the projects (`list_projects`), the conversations of each one
/// (`list_conversations(Some(id))`) and the conversations without a project.
pub async fn load_sidebar(core: Core) -> Result<Sidebar, String> {
    let error =
        |error: talo_core::errors::AppError| format!("Could not load the sidebar: {error}");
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
