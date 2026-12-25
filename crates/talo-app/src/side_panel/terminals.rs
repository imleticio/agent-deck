//! The terminals of the side panel: a shell in the thread's folder per tab, apart from the one under the
//! chat.

use std::path::PathBuf;

use iced::widget::{button, column, container, row, text};
use iced::{Center, Element, Fill, Task};
use talo_terminal::config::{self as terminal_config, Paths};
use talo_terminal::{EventKind, SessionOptions, TerminalSession, terminal_view};

use super::{At, Kind, TabId};
use crate::{App, Message, paste_dialog, styles};

/// Over a shell that exited.
pub const ENDED: &str = "The terminal ended.";
/// Starts another one in its place.
pub const RESTART: &str = "Restart";

impl App {
    /// Starts its shell the first time, and again in another folder if the new thread changed to it and
    /// nothing was typed.
    pub(super) fn terminal_shown(&mut self, at: &At) -> Task<Message> {
        let moved = at.thread.is_none()
            && self.side.unused.get(&at.tab).is_some_and(|folder| *folder != at.folder);
        let had_keyboard = match self.side.terminals.get(&at.tab) {
            Some(_) if !moved => return Task::none(),
            session => session.is_some_and(TerminalSession::is_focused),
        };
        let start = self.start_terminal(at);
        if had_keyboard {
            self.focus_terminal(at.tab);
        }
        if at.thread.is_none() {
            self.side.unused.insert(at.tab, at.folder.clone());
        }
        start
    }

    /// What is typed in a terminal keeps it as it is.
    pub(crate) fn follow_typing(&mut self, event: &talo_terminal::Event) {
        if matches!(event.kind, EventKind::Key(_) | EventKind::Paste(_) | EventKind::ConfirmPaste) {
            let used = self.side.terminals.iter().find(|(_, session)| session.id() == event.id);
            if let Some(tab) = used.map(|(tab, _)| *tab) {
                self.side.unused.remove(&tab);
            }
        }
    }

    /// Gives the keyboard to the terminal of `tab`, if it is one.
    pub(super) fn focus_terminal(&mut self, tab: TabId) {
        if let Some(session) = self.side.terminals.get_mut(&tab) {
            session.set_focused(true);
        }
    }

    fn start_terminal(&mut self, at: &At) -> Task<Message> {
        let config = self
            .terminal_config
            .get_or_insert_with(|| terminal_config::load(&Paths::from_env()))
            .clone();
        let (mut session, output) = TerminalSession::spawn(SessionOptions {
            cwd: at.folder.as_ref().map(PathBuf::from),
            config,
            ..SessionOptions::default()
        });
        // Only a click or a key gives it the keyboard, not opening its thread.
        session.set_focused(false);
        self.side.terminals.insert(at.tab, session);
        output.map(Message::Terminal)
    }

    /// Another shell in the place of one that ended.
    pub(crate) fn restart_terminal(&mut self, tab: TabId) -> Task<Message> {
        if !self.side.terminals.get(&tab).is_some_and(TerminalSession::is_closed) {
            return Task::none();
        }
        self.side.terminals.remove(&tab);
        let start = self.terminal_shown(&self.at(tab));
        self.focus_terminal(tab);
        start
    }

    /// Runs `command` in a new terminal of the panel, as if it was typed there.
    pub(crate) fn run_in_terminal(&mut self, command: &str) -> Task<Message> {
        let (tab, open) = self.open_tab(Kind::Terminal);
        if let Some(session) = self.side.terminals.get_mut(&tab) {
            session.input(format!("{command}\r").as_bytes());
        }
        self.side.unused.remove(&tab);
        open
    }

    /// Ends its shell.
    pub(super) fn terminal_closed(&mut self, tab: TabId) {
        self.side.unused.remove(&tab);
        self.side.terminals.remove(&tab);
    }

    /// The shell of a tab of the panel, once it was shown.
    pub fn side_terminal(&self, tab: TabId) -> Option<&TerminalSession> {
        self.side.terminals.get(&tab)
    }

    pub(super) fn terminal_tab_view(&self, at: &At) -> Element<'_, Message> {
        let p = self.palette;
        let Some(session) = self.side.terminals.get(&at.tab) else {
            return column![].into();
        };
        let ended = session.is_closed().then(|| {
            let restart = button(text(RESTART).size(12))
                .padding([4, 10])
                .style(styles::outline(p))
                .on_press(Message::RestartTerminal(at.tab));
            row![text(ENDED).size(12).color(p.muted_foreground), restart]
                .spacing(12)
                .align_y(Center)
        });
        let screen = container(terminal_view(session).map(Message::Terminal)).width(Fill).height(Fill);
        let terminal = container(column![ended, screen].spacing(8)).padding([4, 14]);
        paste_dialog::over(terminal.into(), paste_dialog::view(p, session))
    }
}
