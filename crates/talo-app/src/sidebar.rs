//! The threads in the sidebar (HU #6, HU #36): what each one says, in its section, and which
//! results were seen. The rules (state, section, order, times) are talo-core's
//! (`services::thread_state`); this gathers what happens in each thread and draws it.

use std::collections::HashMap;
use std::time::SystemTime;

use iced::widget::{button, column, container, hover, row, text, tooltip};
use iced::{Center, Element, Fill, Task};
use talo_core::agents::AgentEvent;
use talo_core::models::{Conversation, RunResult};
use talo_core::services::agent::AgentNotification;
use talo_core::services::thread_state::{Activity, State, arrange, first_line, timestamp};

use crate::give_way;
use crate::icons::{Icon, icon};
use crate::motion;
use crate::organize::{self, Place};
use crate::ring;
use crate::{
    App, Message, Screen, Sidebar, folder_name, medium, projects, styles, theme, truncate,
};

/// Between the sides of the sidebar and what it lists.
pub(crate) const SIDE: f32 = 16.0;

/// What the list says without threads.
pub const NO_THREADS: &str = "No threads yet. Press Cmd+N to start one.";

/// The place of a thread without a repo.
pub const NO_REPOSITORY: &str = "No repository";

/// What can be done with the thread under the pointer.
pub const SETTLE_ROW: &str = "thread-settle";
pub const PIN_ROW: &str = "thread-pin";
pub const UNPIN_ROW: &str = "thread-unpin";

/// The size of the tooltip with a whole request or error; what does not fit is in the thread.
const TOOLTIP: iced::Size = iced::Size::new(480.0, 400.0);

/// What the list knows of each thread that is not in its [`Conversation`].
#[derive(Debug, Default)]
pub(crate) struct Attention {
    /// The threads were loaded once. From then on `unseen` is what counts: a later load could have
    /// been read before the last result was seen.
    loaded: bool,
    window_focused: bool,
    /// The results nobody saw yet, by thread.
    unseen: HashMap<String, Unseen>,
    /// What the run of each thread waits to be answered outside the app, oldest first.
    questions: HashMap<String, Vec<Question>>,
    /// When something last happened in a thread, since the app started.
    active: HashMap<String, SystemTime>,
    working_folded: bool,
    /// Results seen that are being stored.
    storing: usize,
}

#[derive(Debug)]
pub(crate) struct Unseen {
    result: RunResult,
    /// Why it failed; not known after a restart.
    error: Option<String>,
}

#[derive(Debug)]
struct Question {
    id: String,
    text: String,
}

/// A thread as its row shows it.
#[derive(Debug, Clone)]
pub struct ThreadRow<'a> {
    pub conversation: &'a Conversation,
    pub state: State,
    /// `Approval`, `Question`, `Failed`, `Working 2m`, `Done`, or the time since its last activity.
    pub label: String,
    /// `api · fix-auth`: its project or its folder, and its branch, or [`NO_REPOSITORY`].
    pub place: String,
    /// The first line of the request or the error, whole.
    pub detail: Option<String>,
    pub pinned: bool,
    pub settled: bool,
    /// It works or waits for me: it has no `Settle`.
    pub pending: bool,
}

/// The rows of each section, in order.
#[derive(Debug, Clone)]
pub struct Threads<'a> {
    pub pinned: Vec<ThreadRow<'a>>,
    pub active: Vec<ThreadRow<'a>>,
    pub working: Vec<ThreadRow<'a>>,
    pub settled: Vec<ThreadRow<'a>>,
}

impl Attention {
    pub(crate) fn load(&mut self, sidebar: &Sidebar) {
        if std::mem::replace(&mut self.loaded, true) {
            return;
        }
        for thread in sidebar.recent_chats() {
            if let Some(result) = thread.unseen {
                let unseen = Unseen {
                    result,
                    error: None,
                };
                self.unseen.entry(thread.id.clone()).or_insert(unseen);
            }
        }
    }

    pub(crate) fn focus(&mut self, focused: bool) {
        self.window_focused = focused;
    }

    pub(crate) fn is_focused(&self) -> bool {
        self.window_focused
    }

    pub(crate) fn toggle_working(&mut self) {
        self.working_folded = !self.working_folded;
    }

    /// Whether a result that was seen is still being stored.
    pub(crate) fn is_storing(&self) -> bool {
        self.storing > 0
    }

    pub(crate) fn stored(&mut self) {
        self.storing = self.storing.saturating_sub(1);
    }

    /// A message was sent in `id`.
    pub(crate) fn started(&mut self, id: &str) {
        self.unseen.remove(id);
        self.questions.remove(id);
        self.touch(id);
    }

    /// Notes what the run of a thread asks for and how it ends.
    pub(crate) fn follow(&mut self, notification: &AgentNotification) {
        let id = notification.conversation_id.as_str();
        match &notification.event {
            AgentEvent::Attention {
                id: question,
                title,
                detail,
            } => {
                let questions = self.questions.entry(id.to_owned()).or_default();
                if !questions.iter().any(|asked| asked.id == *question) {
                    questions.push(Question {
                        id: question.clone(),
                        text: request_line(title, detail.as_deref().unwrap_or_default()),
                    });
                }
                self.touch(id);
            }
            AgentEvent::AttentionResolved { id: question } => {
                if let Some(questions) = self.questions.get_mut(id) {
                    questions.retain(|asked| asked.id != *question);
                }
            }
            AgentEvent::Approval { .. } | AgentEvent::Question { .. } => self.touch(id),
            AgentEvent::Completed => {
                let result = RunResult::Completed;
                let unseen = Unseen {
                    result,
                    error: None,
                };
                self.unseen.insert(id.to_owned(), unseen);
            }
            _ => {}
        }
    }

    /// The run of `id` ended: nothing waits for an answer any more.
    pub(crate) fn ended(&mut self, id: &str, error: Option<&str>) {
        self.questions.remove(id);
        if let Some(error) = error {
            self.unseen.insert(id.to_owned(), Unseen::failed(error));
        }
        self.touch(id);
    }

    /// The agent of `id` could not be stopped: its reply is stored as failed, unless it ended by
    /// itself.
    pub(crate) fn not_stopped(&mut self, id: &str, error: &str) {
        self.unseen
            .entry(id.to_owned())
            .or_insert_with(|| Unseen::failed(error));
    }

    /// Takes the result of `id` as seen, if nobody saw it yet.
    pub(crate) fn take_unseen(&mut self, id: &str) -> Option<Unseen> {
        self.unseen.remove(id)
    }

    /// Nobody saw it after all.
    pub(crate) fn put_unseen(&mut self, id: &str, unseen: Unseen) {
        self.unseen.insert(id.to_owned(), unseen);
    }

    pub(crate) fn forget(&mut self, id: &str) {
        self.unseen.remove(id);
        self.questions.remove(id);
        self.active.remove(id);
    }

    pub(crate) fn touch(&mut self, id: &str) {
        self.active.insert(id.to_owned(), SystemTime::now());
    }

    fn question(&self, id: &str) -> Option<&str> {
        let question = self.questions.get(id)?.first()?;
        Some(&question.text)
    }
}

impl Unseen {
    fn failed(error: &str) -> Self {
        Self {
            result: RunResult::Failed,
            error: Some(error.to_owned()),
        }
    }
}

/// The first line of what is asked, or its title if that says nothing.
fn request_line(title: &str, detail: &str) -> String {
    first_line(detail).unwrap_or(title).to_owned()
}

impl App {
    /// The threads as the sidebar lists them.
    pub fn threads(&self) -> Threads<'_> {
        let chats = self.sidebar.recent_chats();
        let chats = chats.into_iter().filter(|chat| self.projects.lists(chat));
        let sections = arrange(chats.map(|chat| (chat, self.thread_activity(chat))));
        let rows = |section: Vec<(_, Activity)>| {
            let row = |(conversation, activity)| self.thread_row(conversation, &activity);
            section.into_iter().map(row).collect()
        };
        Threads {
            pinned: rows(sections.pinned),
            active: rows(sections.active),
            working: rows(sections.working),
            settled: rows(sections.settled),
        }
    }

    pub(crate) fn thread_activity(&self, conversation: &Conversation) -> Activity {
        let id = conversation.id.as_str();
        let stored = timestamp(&conversation.updated_at);
        let Place { pinned, settled } = self.organized.place(conversation);
        Activity {
            approval: !self.approvals(id).is_empty(),
            question: self.asks(id).is_some(),
            unseen: self.attention.unseen.get(id).map(|unseen| unseen.result),
            running: self.elapsed(id),
            last: self.attention.active.get(id).map_or(stored, |live| stored.max(*live)),
            pinned,
            settled,
            terminal: self.terminal_state(conversation),
        }
    }

    /// The first line of what the agent of `id` asks: a question of the thread, or something that
    /// is answered outside the app.
    fn asks(&self, id: &str) -> Option<&str> {
        self.question_line(id)
            .or_else(|| self.attention.question(id))
    }

    pub(crate) fn thread_row<'a>(
        &'a self,
        conversation: &'a Conversation,
        activity: &Activity,
    ) -> ThreadRow<'a> {
        let id = conversation.id.as_str();
        let state = activity.state();
        let detail = match state {
            State::Approval => self
                .approvals(id)
                .first()
                .map(|approval| request_line(&approval.title, &approval.detail)),
            State::Question => self.asks(id).map(str::to_owned),
            State::Failed => self
                .attention
                .unseen
                .get(id)
                .and_then(|unseen| first_line(unseen.error.as_deref()?))
                .map(str::to_owned),
            State::Working | State::Done | State::Running | State::Exited | State::Idle => None,
        };
        ThreadRow {
            conversation,
            state,
            label: state.label(activity, self.now),
            place: self.place(conversation),
            detail,
            pinned: activity.pinned.is_some(),
            settled: activity.settled.is_some(),
            pending: activity.is_pending(),
        }
    }

    /// `api · fix-auth`: the project, or without one the repo's folder, and the branch.
    fn place(&self, conversation: &Conversation) -> String {
        let project = conversation.project_id.as_deref().and_then(|id| self.project(id));
        let folder = conversation.repository_path.as_deref().map(folder_name);
        let name = project.map(|project| project.name.as_str()).or(folder);
        match (name, &conversation.branch) {
            (Some(name), Some(branch)) => format!("{name} · {branch}"),
            (Some(name), None) => name.to_owned(),
            (None, _) => NO_REPOSITORY.to_owned(),
        }
    }

    /// The threads were loaded once.
    pub(crate) fn threads_loaded(&self) -> bool {
        self.attention.loaded
    }

    /// Whether `Working` shows only its heading.
    pub fn working_folded(&self) -> bool {
        self.attention.working_folded
    }

    /// The thread on screen, if the window has the focus: its result counts as seen.
    fn watched(&self) -> Option<&str> {
        let shown = self.screen == Screen::Chat
            && self.error.is_none()
            && self.failed_copy.is_none()
            && self.attention.window_focused;
        self.selected().filter(|_| shown)
    }

    /// Takes the result of the watched thread as seen, and stores it. If it cannot be stored, the
    /// row changes the same and the result may come back after a restart.
    pub(crate) fn see(&mut self) -> Option<Task<Message>> {
        let id = self.watched()?.to_owned();
        self.attention.unseen.remove(&id)?;
        let core = self.core.clone()?;
        self.attention.storing += 1;
        Some(Task::perform(
            async move {
                if let Err(error) = core.mark_seen(id).await {
                    eprintln!("Could not store that a result was seen: {error}");
                }
            },
            |()| Message::SeenStored,
        ))
    }

    /// The sections that have threads, with their rows, or [`NO_THREADS`]; nothing until they are
    /// loaded.
    pub(crate) fn threads_view(&self, title_chars: usize) -> Element<'_, Message> {
        let p = self.palette;
        let threads = self.threads();
        let view = |row| self.thread_view(row, title_chars);
        let settled = |row| self.settled_view(row, title_chars);
        let sections: Vec<Element<'_, Message>> = [
            self.section_view("Pinned", threads.pinned, None, view),
            self.section_view("Active", threads.active, None, view),
            self.section_view(
                "Working",
                threads.working,
                Some((self.working_folded(), Message::ToggleWorking)),
                view,
            ),
            self.section_view(
                "Settled",
                threads.settled,
                Some((
                    self.settled_folded(),
                    Message::Organize(organize::Event::ToggleSettled),
                )),
                settled,
            ),
        ]
        .into_iter()
        .flatten()
        .collect();
        if sections.is_empty() {
            let none = match self.project_filter() {
                Some(_) => projects::NO_THREADS,
                None => NO_THREADS,
            };
            let empty = self.attention.loaded.then_some(none);
            return container(text(empty.unwrap_or_default()).size(12).color(p.muted_foreground))
                .padding([6, 8])
                .into();
        }
        column(sections).spacing(2).into()
    }

    /// `name` and how many threads it has, then their rows; nothing without any. `fold`: whether
    /// only the heading shows, and what a click on it says.
    fn section_view<'a>(
        &self,
        name: &str,
        threads: Vec<ThreadRow<'a>>,
        fold: Option<(bool, Message)>,
        view: impl Fn(ThreadRow<'a>) -> Element<'a, Message>,
    ) -> Option<Element<'a, Message>> {
        if threads.is_empty() {
            return None;
        }
        let p = self.palette;
        let heading = text(format!("{name} {}", threads.len()))
            .size(12)
            .font(medium())
            .color(p.muted_foreground);
        let (heading, folded): (Element<'a, Message>, bool) = match fold {
            None => (container(heading).padding([6, 8]).into(), false),
            Some((folded, toggle)) => {
                let arrow = if folded {
                    Icon::ChevronRight
                } else {
                    Icon::ChevronDown
                };
                let label = row![heading, icon(arrow, 12.0, p.muted_foreground)]
                    .spacing(4)
                    .align_y(Center);
                let heading = button(label)
                    .width(Fill)
                    .padding([6, 8])
                    .style(styles::list_item(p, self.sidebar_surface(), false))
                    .on_press(toggle);
                (heading.into(), folded)
            }
        };
        let mut section = column![heading].spacing(2);
        if !folded {
            section = section.push(column(threads.into_iter().map(view)).spacing(2));
        }
        Some(section.into())
    }

    /// A settled thread in one line: its title and its time. Over it, `Move to Active`.
    pub(crate) fn settled_view<'a>(&self, thread: ThreadRow<'a>, title_chars: usize) -> Element<'a, Message> {
        let p = self.palette;
        let surface = self.sidebar_surface();
        let id = thread.conversation.id.clone();
        let active = self.selected() == Some(id.as_str());
        let chars = title_chars.saturating_sub(thread.label.chars().count());
        let title = text(truncate(&thread.conversation.title, chars))
            .size(12)
            .wrapping(text::Wrapping::None);
        let line = row![
            container(title).width(Fill).clip(true),
            state_view(p, surface, thread.state, thread.label, self.moves())
        ]
        .spacing(8)
        .align_y(Center);
        let row = button(line)
            .width(Fill)
            .padding([6, 8])
            .style(styles::list_item(p, surface, active))
            .on_press(Message::Open(id.clone()));
        let back = Message::Organize(organize::Event::MoveToActive(id));
        self.with_actions(row, vec![(organize::MOVE_TO_ACTIVE, back)])
    }

    /// `row` with `actions` over its right end while the pointer is on it.
    pub(crate) fn with_actions<'a>(
        &self,
        row: impl Into<Element<'a, Message>>,
        actions: Vec<(&'static str, Message)>,
    ) -> Element<'a, Message> {
        let style = |message| (styles::row_action(self.palette, self.sidebar_surface()), message);
        let actions = actions.into_iter().map(|(label, message)| {
            let (style, message) = style(message);
            button(text(label).size(11)).padding([2, 6]).style(style).on_press(message).into()
        });
        self.over_row(row, actions.collect())
    }

    /// The same with an icon for each, whose name is seen with the pointer on it.
    pub(crate) fn with_icons<'a>(
        &self,
        row: impl Into<Element<'a, Message>>,
        actions: Vec<IconAction>,
    ) -> Element<'a, Message> {
        let p = self.palette;
        let actions = actions.into_iter().map(|(id, mark, name, message)| {
            let action = button(icon(mark, 12.0, p.sidebar_foreground))
                .padding(4)
                .style(styles::row_action(p, self.sidebar_surface()))
                .on_press(message);
            let name = container(text(name).size(12)).padding([4, 8]).style(styles::menu(p));
            tooltip(container(action).id(id), name, tooltip::Position::Top).gap(4).into()
        });
        self.over_row(row, actions.collect())
    }

    fn over_row<'a>(
        &self,
        row: impl Into<Element<'a, Message>>,
        actions: Vec<Element<'a, Message>>,
    ) -> Element<'a, Message> {
        let actions = container(iced::widget::Row::with_children(actions).spacing(4))
            .align_right(Fill)
            .padding([5, 6]);
        hover(row, actions)
    }

    /// A row: the title and the state; the place and the mark of the agent, unless what it is under says
    /// it; the request or the error. A click opens the thread. Over it, `Pin` or `Unpin`, and `Settle` if
    /// nothing is pending.
    pub(crate) fn thread_view<'a>(&self, thread: ThreadRow<'a>, title_chars: usize) -> Element<'a, Message> {
        let p = self.palette;
        let surface = self.sidebar_surface();
        let conversation = thread.conversation;
        let active = self.selected() == Some(conversation.id.as_str());
        let line = |content: &str, max_chars| {
            text(truncate(content, max_chars))
                .size(12)
                .wrapping(text::Wrapping::None)
        };
        // `title_chars` counts an icon before the title: here it is the one of the state.
        let icon = if state_mark(p, thread.state).is_none() { 3 } else { 0 };
        let chars = (title_chars + icon).saturating_sub(thread.label.chars().count());
        let title = line(&conversation.title, chars);
        let terminal = conversation.terminal.as_ref().map(|terminal| Self::terminal_mark(&terminal.agent));
        let mark = match terminal {
            Some(mark) => Some(crate::icons::icon(mark, 14.0, self.mark_color(mark))),
            None => self.agent_mark_view(conversation.agent_id.as_deref()),
        };
        // By project, only another agent than the usual one is told apart.
        let usual = terminal.is_none() && self.agent_mark(None) == self.agent_mark(conversation.agent_id.as_deref());
        let (other, place) = if self.by_project() {
            (mark.filter(|_| !usual), None)
        } else {
            let place = line(&thread.place, title_chars).color(surface.text(p.muted_foreground, 0.75));
            let place = container(place).width(Fill).clip(true);
            (None, Some(row![place, mark].spacing(8).align_y(Center)))
        };
        let title = if active { title.font(medium()) } else { title };
        let id = conversation.id.clone();
        let mut actions = vec![if thread.pinned {
            let unpin = Message::Organize(organize::Event::Unpin(id.clone()));
            (UNPIN_ROW, Icon::Pin, organize::UNPIN, unpin)
        } else {
            let pin = Message::Organize(organize::Event::Pin(id.clone()));
            (PIN_ROW, Icon::Pin, organize::PIN, pin)
        }];
        if !thread.pending {
            let settle = Message::Organize(organize::Event::Settle(id.clone()));
            actions.push((SETTLE_ROW, Icon::Check, organize::SETTLE, settle));
        }
        // Without a section that says it.
        let pin = thread.pinned && self.by_project();
        let pin = pin.then(|| crate::icons::icon(Icon::Pin, 11.0, p.muted_foreground));
        let state = state_view(p, surface, thread.state, thread.label, self.moves());
        // The actions come in its place.
        let over = give_way::Over::default();
        let state = give_way::end(state, over.clone());
        let mut content = column![
            row![pin, other, container(title).width(Fill).clip(true), state]
            .spacing(8)
            .align_y(Center),
            place,
        ]
        .spacing(4);
        if let Some(detail) = thread.detail {
            let cut = line(&detail, title_chars).color(p.muted_foreground);
            let whole = container(
                container(
                    text(detail)
                        .size(12)
                        .wrapping(text::Wrapping::WordOrGlyph),
                )
                .clip(true),
            )
            .padding([6, 10])
            .max_width(TOOLTIP.width)
            .max_height(TOOLTIP.height)
            .style(styles::settings_card(p));
            content = content.push(tooltip(cut, whole, tooltip::Position::Right).gap(8));
        }
        let row = button(content)
            .width(Fill)
            .padding(if self.by_project() { [6, 8] } else { [8, 8] })
            .style(styles::list_item(p, surface, active))
            .on_press(Message::Open(id));
        self.with_icons(give_way::row(row, over), actions)
    }
}

/// The id of an action over a row, its icon, its name and what it does.
pub(crate) type IconAction = (&'static str, Icon, &'static str, Message);

/// The icon and the color of a state; `Idle` has none: it shows a time.
pub fn state_mark(p: &theme::Palette, state: State) -> Option<(Icon, iced::Color)> {
    match state {
        State::Approval => Some((Icon::Approval, p.approval)),
        State::Question => Some((Icon::Question, p.question)),
        State::Failed => Some((Icon::Failed, p.failed)),
        State::Working => Some((Icon::Working, p.working)),
        State::Done => Some((Icon::Done, p.done)),
        State::Running => Some((Icon::Shell, p.muted_foreground)),
        State::Exited | State::Idle => None,
    }
}

/// Between the icon of a state and its words.
pub(crate) const STATE_GAP: f32 = 4.0;

/// The icon of a state and its words; if it `moves`, the one of `Working` turns and its words shine.
pub(crate) fn state_view<'a>(
    p: &'static theme::Palette,
    surface: styles::Surface,
    state: State,
    label: String,
    moves: bool,
) -> Element<'a, Message> {
    let label = text(label).size(11).font(iced::Font::DEFAULT).wrapping(text::Wrapping::None);
    match state_mark(p, state) {
        Some((_, color)) if state == State::Working => {
            let label = motion::shimmer(label, color, p.foreground, moves);
            row![ring::spinner(12.0, color, moves), label].spacing(STATE_GAP).align_y(Center).into()
        }
        Some((mark, color)) => {
            row![icon(mark, 12.0, color), label.color(color)].spacing(STATE_GAP).align_y(Center).into()
        }
        None => label.color(surface.text(p.muted_foreground, 0.75)).into(),
    }
}
