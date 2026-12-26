//! The terminals under the chat (HU #46): up to [`MOST`] per thread, side by side or one over the
//! other, in a panel with a height of its own. Those of the side panel are apart
//! ([`side_panel`](crate::side_panel)).

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Instant;

use iced::widget::pane_grid::{self, Axis, Pane, PaneGrid};
use iced::widget::{button, column, container, mouse_area, row, rule, space, stack, text, tooltip};
use iced::{Center, Element, Fill, Padding, Task, border, keyboard, mouse};
use talo_terminal::config::{self as terminal_config, Config, Paths};
use talo_terminal::{EventKind, SessionId, SessionOptions, TerminalSession, terminal_view};

use crate::icons::{Icon, icon};
use crate::{App, Message, Screen, medium, motion, paste_dialog, styles};

/// The terminals a thread can have.
pub const MOST: usize = 4;
/// Said when another one is asked for.
pub const FULL: &str = "This thread already has 4 terminals";

pub const SPLIT_RIGHT: &str = "Split right";
pub const NEW_TERMINAL: &str = "New terminal";
pub const CLOSE_TERMINAL: &str = "Close terminal";
/// Starts another shell in the place of one that ended.
pub const RESTART: &str = "Restart";

/// The question before closing a terminal with a program in front.
pub const QUESTION: &str = "Close terminal?";
pub const CANCEL: &str = "Cancel";
pub const CLOSE: &str = "Close";

/// The panel's height: at first, the least, and the most of the window's.
pub const HEIGHT: f32 = 280.0;
pub const HEIGHT_MIN: f32 = 180.0;
pub const HEIGHT_MOST: f32 = 0.75;
/// The strip at its top edge that changes it.
pub const GRIP: f32 = 6.0;

/// Between two terminals, where the space is shared out, and the least each one keeps.
const GAP: f32 = 6.0;
const PANE_MIN: f32 = 72.0;
const BAR: f32 = 28.0;

/// The id of the strip.
pub const EDGE: &str = "terminals-edge";
/// The id of the panel.
pub const PANEL: &str = "terminals";

/// `Shell exited with code 0`
pub fn exited(code: u32) -> String {
    format!("Shell exited with code {code}")
}

/// `"npm" is still running and will be stopped.`
pub fn running(program: &str) -> String {
    format!("\"{program}\" is still running and will be stopped.")
}

#[derive(Debug, Clone)]
pub enum Event {
    /// Another terminal at the right of the active one.
    SplitRight,
    /// Another one under it.
    SplitDown,
    /// Closes the active one, or asks first.
    Close,
    /// Cmd+W: as [`Event::Close`], if a terminal of the panel has the keyboard.
    CloseKey,
    /// `Close` in the question.
    ConfirmClose,
    CancelClose,
    /// Another shell in the place of the one that ended.
    Restart(SessionId),
    /// A click on a terminal, its title included.
    Clicked(Pane),
    /// The line between two terminals moved.
    Shared(pane_grid::ResizeEvent),
    /// The top edge was grabbed, moved to this y of the window, and released.
    Grabbed,
    Dragged(f32),
    Released,
    /// The keyboard is not for the terminals any more.
    Leave,
}

/// The terminals of a thread; there is always one.
struct Terminals {
    panes: pane_grid::State<TerminalSession>,
    /// The one that has the keyboard, or had it last: the buttons are for it.
    active: Pane,
}

struct Question {
    session: SessionId,
    program: String,
}

#[derive(Clone, Copy)]
struct Drag {
    /// The panel's height when it was grabbed, and where the mouse was first seen.
    height: f32,
    from: Option<f32>,
}

pub(crate) struct Panel {
    /// By thread, since they were first shown and while the app runs.
    threads: HashMap<String, Terminals>,
    /// Shown, for every thread.
    pub(crate) visible: bool,
    height: f32,
    drag: Option<Drag>,
    question: Option<Question>,
    /// Since when it says [`FULL`].
    full: Option<Instant>,
}

impl Default for Panel {
    fn default() -> Self {
        Self {
            threads: HashMap::new(),
            visible: false,
            height: HEIGHT,
            drag: None,
            question: None,
            full: None,
        }
    }
}

impl Panel {
    pub(crate) fn sessions_mut(&mut self) -> impl Iterator<Item = &mut TerminalSession> {
        self.threads.values_mut().flat_map(|thread| thread.panes.iter_mut().map(|(_, session)| session))
    }

    pub(crate) fn is_dragged(&self) -> bool {
        self.drag.is_some()
    }

    /// Ends the shells of a thread that is not there any more.
    pub(crate) fn forget(&mut self, thread: &str) {
        self.threads.remove(thread);
    }

    /// The terminals of a thread whose shell runs.
    pub(crate) fn live(&self, thread: &str) -> usize {
        let panes = self.threads.get(thread).into_iter().flat_map(|thread| thread.panes.iter());
        panes.filter(|(_, session)| !has_ended(session)).count()
    }

    /// The session that has the keyboard is the active one of its thread.
    pub(crate) fn follow_focus(&mut self) {
        for thread in self.threads.values_mut() {
            let focused = thread.panes.iter().find(|(_, session)| session.is_focused());
            if let Some((pane, _)) = focused {
                thread.active = *pane;
            }
        }
    }

    /// Typing in a terminal takes [`FULL`] away; not the shortcut that asked for another one, nor its
    /// keys as they are let go.
    pub(crate) fn follow_typing(&mut self, event: &talo_terminal::Event) {
        let typed = |key: &keyboard::Event| {
            matches!(key, keyboard::Event::KeyPressed { modifiers, .. } if !modifiers.command())
        };
        if matches!(&event.kind, EventKind::Key(key) if typed(key)) {
            self.full = None;
        }
    }
}

/// It takes no more keys.
fn has_ended(session: &TerminalSession) -> bool {
    session.is_closed() || session.failed_to_start()
}

/// While the top edge is grabbed: the mouse's moves and its release, wherever it is.
pub fn drag_event(
    event: iced::Event,
    _status: iced::event::Status,
    _window: iced::window::Id,
) -> Option<Message> {
    match event {
        iced::Event::Mouse(mouse::Event::CursorMoved { position }) => {
            Some(Message::Terminals(Event::Dragged(position.y)))
        }
        iced::Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
            Some(Message::Terminals(Event::Released))
        }
        _ => None,
    }
}

impl App {
    /// Whether the panel is shown.
    pub fn terminal_visible(&self) -> bool {
        self.panel.visible
    }

    /// The active terminal of a conversation, if one was ever shown.
    pub fn terminal(&self, conversation_id: &str) -> Option<&TerminalSession> {
        let thread = self.panel.threads.get(conversation_id)?;
        thread.panes.get(thread.active)
    }

    /// Every terminal of a conversation and how they share the panel.
    pub fn terminal_panes(&self, conversation_id: &str) -> Option<&pane_grid::State<TerminalSession>> {
        Some(&self.panel.threads.get(conversation_id)?.panes)
    }

    /// The height of the panel in this window.
    pub fn terminals_height(&self) -> f32 {
        self.fit_terminals(self.panel.height)
    }

    /// The program of the question before closing a terminal, while it is seen.
    pub fn close_terminal_question(&self) -> Option<&str> {
        let question = self.panel.question.as_ref()?;
        let shown = self.screen == Screen::Chat && self.error.is_none();
        let mut sessions = self.panel_sessions().filter(|_| shown);
        sessions.any(|session| session.id() == question.session).then_some(&question.program)
    }

    fn fit_terminals(&self, height: f32) -> f32 {
        height.min(self.window_size().height * HEIGHT_MOST).max(HEIGHT_MIN)
    }

    /// The terminals of the open thread, if they are shown.
    pub(crate) fn panel_sessions(&self) -> impl Iterator<Item = &TerminalSession> {
        let open = self.selected().filter(|_| self.panel.visible);
        let thread = open.and_then(|id| self.panel.threads.get(id));
        thread.into_iter().flat_map(|thread| thread.panes.iter().map(|(_, session)| session))
    }

    /// A terminal of the panel has the keyboard, so Cmd+N, Cmd+D and Cmd+W are for it.
    pub(crate) fn panel_has_keyboard(&self) -> bool {
        self.screen == Screen::Chat && self.panel_sessions().any(TerminalSession::is_focused)
    }

    fn open_terminals(&mut self) -> Option<&mut Terminals> {
        let id = self.selected()?.to_owned();
        self.panel.threads.get_mut(&id)
    }

    /// The font and the colors of every terminal, read once.
    pub(crate) fn terminal_config(&mut self) -> Config {
        self.terminal_config
            .get_or_insert_with(|| terminal_config::load(&Paths::from_env()))
            .clone()
    }

    /// A shell in `folder`, or in `$HOME`.
    pub(crate) fn new_session(&mut self, folder: Option<PathBuf>) -> (TerminalSession, Task<Message>) {
        let config = self.terminal_config();
        let (session, output) = TerminalSession::spawn(SessionOptions {
            cwd: folder,
            config,
            ..SessionOptions::default()
        });
        (session, output.map(Message::Terminal))
    }

    /// A shell in the folder of the open thread.
    fn thread_session(&mut self) -> (TerminalSession, Task<Message>) {
        let folder = self.chat.as_ref().and_then(|chat| chat.conversation.repository_path.clone());
        self.new_session(folder.map(PathBuf::from))
    }

    /// Cmd+J.
    pub(crate) fn toggle_terminals(&mut self) -> Task<Message> {
        if self.chat.is_none() {
            return Task::none();
        }
        self.panel.visible = !self.panel.visible;
        if self.panel.visible {
            self.uncover_chat();
            return self.show_terminals(true);
        }
        self.panel.question = None;
        for session in self.sessions_mut() {
            session.set_focused(false);
        }
        self.focus_center()
    }

    /// Shows the terminals of the open thread, starting one if it has none; one that ended stays so.
    /// `focus` gives the keyboard to the active one.
    pub(crate) fn show_terminals(&mut self, focus: bool) -> Task<Message> {
        let Some(id) = self.selected().map(str::to_owned) else {
            return Task::none();
        };
        self.panel.question = None;
        self.panel.full = None;
        let mut started = Task::none();
        if !self.panel.threads.contains_key(&id) {
            let (session, output) = self.thread_session();
            let (panes, active) = pane_grid::State::new(session);
            self.panel.threads.insert(id, Terminals { panes, active });
            started = output;
        }
        for session in self.sessions_mut() {
            session.set_focused(false);
        }
        if focus { Task::batch([started, self.focus_active()]) } else { started }
    }

    /// Gives the keyboard to the active terminal of the open thread, and only to it.
    fn focus_active(&mut self) -> Task<Message> {
        let unfocus = self.release_keyboard();
        if let Some(thread) = self.open_terminals()
            && let Some(session) = thread.panes.get_mut(thread.active)
        {
            session.set_focused(true);
        }
        unfocus
    }

    pub(crate) fn terminals_event(&mut self, event: Event) -> Task<Message> {
        match event {
            Event::SplitRight => return self.split_terminal(Axis::Vertical),
            Event::SplitDown => return self.split_terminal(Axis::Horizontal),
            Event::CloseKey if !self.panel_has_keyboard() => {}
            Event::Close | Event::CloseKey => {
                let active = self.selected().and_then(|id| self.terminal(id));
                let Some(session) = active else {
                    return Task::none();
                };
                if let Some(program) = session.program_in_front() {
                    self.panel.question = Some(Question { session: session.id(), program });
                    return self.release_keyboard();
                }
                let id = session.id();
                return self.close_terminal(id);
            }
            Event::ConfirmClose => {
                if let Some(question) = self.panel.question.take() {
                    return self.close_terminal(question.session);
                }
            }
            Event::CancelClose => {
                if self.panel.question.take().is_some() {
                    return self.focus_active();
                }
            }
            Event::Restart(id) => return self.restart_in_panel(id),
            Event::Clicked(pane) => {
                if let Some(thread) = self.open_terminals()
                    && thread.panes.get(pane).is_some()
                {
                    thread.active = pane;
                    return self.focus_active();
                }
            }
            Event::Shared(pane_grid::ResizeEvent { split, ratio }) => {
                if let Some(thread) = self.open_terminals() {
                    thread.panes.resize(split, ratio);
                }
                // The press on the line took the keyboard away.
                return self.focus_active();
            }
            Event::Grabbed => {
                let height = self.terminals_height();
                self.panel.drag = Some(Drag { height, from: None });
            }
            Event::Dragged(y) => {
                if let Some(drag) = &mut self.panel.drag {
                    let from = *drag.from.get_or_insert(y);
                    let height = drag.height + from - y;
                    self.panel.height = self.fit_terminals(height);
                }
            }
            Event::Released => {
                // The press on the edge took the keyboard away.
                if self.panel.drag.take().is_some() {
                    return self.focus_active();
                }
            }
            Event::Leave => {
                for session in self.panel.sessions_mut() {
                    session.set_focused(false);
                }
            }
        }
        Task::none()
    }

    /// Another terminal beside the active one, with the keyboard.
    fn split_terminal(&mut self, axis: Axis) -> Task<Message> {
        let Some(count) = self.open_terminals().map(|thread| thread.panes.len()) else {
            return Task::none();
        };
        if count >= MOST {
            self.panel.full.get_or_insert_with(Instant::now);
            return self.focus_active();
        }
        let (session, started) = self.thread_session();
        if let Some(thread) = self.open_terminals()
            && let Some((pane, _)) = thread.panes.split(axis, thread.active, session)
        {
            thread.active = pane;
        }
        Task::batch([started, self.focus_active()])
    }

    /// Ends the shell of a terminal of the open thread. The one beside it takes its place, and with the
    /// last one the panel hides.
    fn close_terminal(&mut self, id: SessionId) -> Task<Message> {
        self.panel.full = None;
        let Some(thread) = self.open_terminals() else {
            return Task::none();
        };
        let Some(pane) = pane_of(thread, id) else {
            return Task::none();
        };
        if let Some((_, beside)) = thread.panes.close(pane) {
            thread.active = beside;
            return self.focus_active();
        }
        if let Some(open) = self.selected().map(str::to_owned) {
            self.panel.forget(&open);
        }
        self.panel.visible = false;
        self.focus_center()
    }

    fn restart_in_panel(&mut self, id: SessionId) -> Task<Message> {
        let ended = self.open_terminals().and_then(|thread| {
            let pane = pane_of(thread, id)?;
            thread.panes.get(pane).is_some_and(has_ended).then_some(pane)
        });
        let Some(pane) = ended else {
            return Task::none();
        };
        let (session, started) = self.thread_session();
        if let Some(thread) = self.open_terminals()
            && let Some(place) = thread.panes.get_mut(pane)
        {
            *place = session;
            thread.active = pane;
        }
        Task::batch([started, self.focus_active()])
    }

    /// The panel under the chat, that unfolds and folds: it is always there.
    pub(crate) fn terminals_view(&self) -> Element<'_, Message> {
        let p = self.palette;
        let chat = self.error.is_none() && self.screen == Screen::Chat;
        let thread = self.selected().and_then(|id| self.panel.threads.get(id));
        let edge = mouse_area(container(rule::horizontal(1).style(styles::divider(styles::over(
            p.background,
            p.border,
        ))))
        .id(EDGE)
        .height(GRIP))
        .interaction(mouse::Interaction::ResizingVertically)
        .on_press(Message::Terminals(Event::Grabbed))
        // A click too quick for [`drag_event`]'s subscription still ends here.
        .on_release(Message::Terminals(Event::Released));
        let terminals = thread.map(|thread| {
            let grid = PaneGrid::new(&thread.panes, |pane, session, _| {
                pane_grid::Content::new(self.pane_view(thread, pane, session))
            })
            .spacing(GAP)
            .min_size(PANE_MIN)
            .on_click(|pane| Message::Terminals(Event::Clicked(pane)))
            .on_resize(2, |event| Message::Terminals(Event::Shared(event)));
            container(grid).padding([0, 12])
        });
        // Empty, it folds after its last terminal closed.
        let panel = column![edge, terminals, space().height(8)].height(self.terminals_height());
        let full = self.panel.full.map(|since| {
            let words = container(text(FULL).size(12)).padding([6, 12]).style(styles::menu(p));
            let words = motion::pop(words, self.moves().then_some(since));
            container(words).center_x(Fill).align_bottom(Fill).padding(16)
        });
        let panel = container(stack![panel, full]).id(PANEL).height(self.terminals_height());
        motion::unfold(panel, chat && self.panel.visible && thread.is_some(), chat && self.moves())
    }

    /// A terminal under its title, with the buttons of the panel if they are for it.
    fn pane_view<'a>(
        &'a self,
        thread: &'a Terminals,
        pane: Pane,
        session: &'a TerminalSession,
    ) -> Element<'a, Message> {
        let p = self.palette;
        let several = thread.panes.len() > 1;
        let active = thread.active == pane;
        let color = if active { p.foreground } else { p.muted_foreground };
        let title = text(session.title()).size(12).font(medium()).color(color).wrapping(text::Wrapping::None);
        let buttons = active.then(|| {
            let room = thread.panes.len() < MOST;
            row![
                self.pane_button(Icon::SplitRight, SPLIT_RIGHT, room.then_some(Event::SplitRight)),
                self.pane_button(Icon::Plus, NEW_TERMINAL, room.then_some(Event::SplitDown)),
                self.pane_button(Icon::Close, CLOSE_TERMINAL, Some(Event::Close)),
            ]
            .spacing(2)
        });
        let bar = row![container(title).width(Fill).clip(true), buttons]
            .spacing(8)
            .height(BAR)
            .align_y(Center)
            .padding([0, 4]);
        let ended = has_ended(session);
        let end = row![
            session.exit_code().map(|code| text(exited(code)).size(12).color(p.muted_foreground)),
            button(text(RESTART).size(12))
                .padding([4, 10])
                .style(styles::outline(p))
                .on_press(Message::Terminals(Event::Restart(session.id()))),
        ]
        .spacing(12)
        .align_y(Center)
        .padding([6, 4]);
        let screen = container(terminal_view(session).map(Message::Terminal)).padding([0, 4]).height(Fill);
        let content = column![bar, screen, motion::unfold(end, ended, self.moves())];
        let line = if session.is_focused() { p.primary } else { styles::over(p.background, p.border) };
        container(content)
            .padding(Padding { top: 0.0, right: 6.0, bottom: 6.0, left: 6.0 })
            .width(Fill)
            .height(Fill)
            .style(move |_| container::Style {
                border: if several { border::rounded(8).width(1).color(line) } else { border::rounded(8) },
                ..container::Style::default()
            })
            .into()
    }

    fn pane_button(&self, kind: Icon, name: &'static str, does: Option<Event>) -> Element<'_, Message> {
        let p = self.palette;
        let color = if does.is_some() { p.muted_foreground } else { styles::mix(p.background, p.muted_foreground, 0.35) };
        let button = button(icon(kind, 14.0, color))
            .padding(5)
            .style(styles::ghost(p))
            .on_press_maybe(does.map(Message::Terminals));
        let words = container(text(name).size(12)).padding([4, 8]).style(styles::menu(p));
        tooltip(container(button).id(name), words, tooltip::Position::Top).gap(6).into()
    }

    /// What a terminal of the panel asks, over the chat too.
    pub(crate) fn terminals_dialog(&self) -> Option<Element<'_, Message>> {
        let p = self.palette;
        let Some(program) = self.close_terminal_question() else {
            let panel = self.panel_sessions().filter(|_| self.screen == Screen::Chat && self.error.is_none());
            return panel.chain(self.center_session()).find_map(|session| paste_dialog::view(p, session));
        };
        let choice = |label, event| {
            button(text(label).size(13)).padding([6, 14]).on_press(Message::Terminals(event))
        };
        let buttons = row![
            space::horizontal(),
            choice(CANCEL, Event::CancelClose).style(styles::outline(p)),
            choice(CLOSE, Event::ConfirmClose).style(styles::danger(p)),
        ]
        .spacing(8);
        Some(paste_dialog::card(p, QUESTION.to_owned(), running(program), buttons.into()))
    }
}

fn pane_of(thread: &Terminals, id: SessionId) -> Option<Pane> {
    thread.panes.iter().find(|(_, session)| session.id() == id).map(|(pane, _)| *pane)
}
