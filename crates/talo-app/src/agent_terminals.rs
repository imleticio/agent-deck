//! Threads whose agent runs in a terminal in the place of the chat (HU #4): starting one from the empty
//! thread, showing it, and how it ends. Which agents there are and what runs for each one is talo-core's
//! ([`talo_core::terminal_agents`]).

use std::collections::HashMap;
use std::time::{Duration, Instant};

use iced::widget::{button, column, container, row, space, text};
use iced::{Center, Element, Fill, Task};
use talo_core::models::{Conversation, TerminalEnd, TerminalThread};
use talo_core::services::thread_state::TerminalState;
use talo_core::terminal_agents::{self, CLAUDE, Catalog, INHERITED_ENV, Launch, TerminalAgent};
use talo_terminal::{Environment, SessionId, SessionOptions, TerminalSession, terminal_view};

use crate::icons::{Icon, icon};
use crate::{App, Chat, Draft, Message, Screen, close_dialog, motion, ring, styles};

/// The group of the model control with these agents.
pub const GROUP: &str = "Terminal";
/// Creates the thread and runs its agent.
pub const START: &str = "Start";
pub const RESTART: &str = "Restart";
/// Goes on with the session it had.
pub const RESUME: &str = "Resume";
/// In the menu of the thread.
pub const STOP: &str = "Stop agent";

pub const STOPPED_WITH_APP: &str = "The agent stopped when Talo closed";
pub const STOPPED: &str = "The agent was stopped";
/// For one that could not start after all: the screen says why.
pub const NOT_STARTED: &str = "The agent could not start";

/// How long an agent has to end once it is asked; then it is ended.
pub const GRACE: Duration = Duration::from_secs(5);

/// The id of the button that starts it, of its terminal, and of what it ended with.
pub const START_BUTTON: &str = "agent-start";
pub const SCREEN: &str = "agent-terminal";
pub const END: &str = "agent-end";

/// `Exited with code 1`
pub fn exited(code: u32) -> String {
    format!("Exited with code {code}")
}

/// In the place of the message field, with an agent of the terminal chosen.
pub fn note(agent: &str) -> String {
    format!("{agent} opens in its own terminal, with its own settings and permissions.")
}

/// Its command is not known any more.
fn gone(agent: &str) -> String {
    format!("Could not start {agent}: it is not in config.toml any more")
}

#[derive(Debug, Clone)]
pub enum Event {
    /// Runs the agent chosen in the empty thread.
    Start,
    /// Its thread was created, or why not.
    Started(Result<Box<(Conversation, Launch)>, String>),
    /// Runs the agent of a thread again; `resumes`: it goes on with its session.
    Restart { thread: String, resumes: bool },
    Restarted {
        thread: String,
        result: Result<Box<(Conversation, Launch)>, String>,
    },
    Stop(String),
    /// How an agent ended is stored, or could not be.
    Stored,
}

struct Running {
    session: TerminalSession,
    /// The user asked it to end.
    stopping: bool,
    /// Its end was already told.
    ended: bool,
}

#[derive(Default)]
pub(crate) struct AgentTerminals {
    catalog: Catalog,
    /// The terminals started since the app did, by thread; also the ones that ended.
    threads: HashMap<String, Running>,
    /// What is known of those threads: a list loaded later could have been read before it was stored.
    known: HashMap<String, TerminalThread>,
    /// The thread of the empty one is being created.
    starting: bool,
    /// The threads whose agent is about to run again.
    restarting: Vec<String>,
    /// Ends that are being stored.
    storing: usize,
}

impl AgentTerminals {
    pub(crate) fn sessions_mut(&mut self) -> impl Iterator<Item = &mut TerminalSession> {
        self.threads.values_mut().map(|running| &mut running.session)
    }

    fn live(&self) -> impl Iterator<Item = (&String, &Running)> {
        self.threads.iter().filter(|(_, running)| !running.ended)
    }

    /// The threads whose agent runs.
    pub(crate) fn running(&self) -> impl Iterator<Item = &String> {
        self.live().map(|(id, _)| id)
    }

    /// The agents that closing the app would stop, with those about to run.
    pub(crate) fn working(&self) -> usize {
        self.live().count() + usize::from(self.starting) + self.restarting.len()
    }

    /// Whether the agent of `thread` is about to run again.
    pub(crate) fn restarts(&self, thread: &str) -> bool {
        self.restarting.iter().any(|id| id == thread)
    }

    pub(crate) fn is_storing(&self) -> bool {
        self.storing > 0
    }

    /// Ends the agent of a thread that is not there any more.
    pub(crate) fn forget(&mut self, thread: &str) {
        self.threads.remove(thread);
        self.known.remove(thread);
    }

    pub(crate) fn catalog(&self) -> &Catalog {
        &self.catalog
    }

    /// Reads the agents again: the user may have changed the file. It is a small one.
    pub(crate) fn load(&mut self) {
        let file = terminal_agents::config_file();
        self.catalog = file.map_or_else(Catalog::default, |file| Catalog::load(&file));
    }

    /// What stops every agent, one beside the other. Blocking.
    pub(crate) fn stop_all(&self) -> impl FnOnce() + Send + 'static {
        let stoppers: Vec<_> = self.live().filter_map(|(_, running)| running.session.stopper()).collect();
        move || {
            std::thread::scope(|scope| {
                for stopper in &stoppers {
                    scope.spawn(|| stopper.stop(GRACE));
                }
            });
        }
    }

    /// [`AgentTerminals::stop_all`] ended: the database says nothing of how, so they stopped with the app.
    pub(crate) fn all_stopped(&mut self) {
        for running in self.threads.values_mut() {
            running.ended = true;
        }
    }
}

impl App {
    /// The agent that runs in a terminal in the place of a chat, if this thread is of one.
    pub fn terminal_thread<'a>(&'a self, conversation: &'a Conversation) -> Option<&'a TerminalThread> {
        let stored = conversation.terminal.as_ref()?;
        Some(self.agent_terminals.known.get(&conversation.id).unwrap_or(stored))
    }

    /// The terminal of the agent of a thread, if it ran since the app started.
    pub fn agent_terminal(&self, thread: &str) -> Option<&TerminalSession> {
        Some(&self.agent_terminals.threads.get(thread)?.session)
    }

    /// The terminal in the center, if it is shown.
    pub(crate) fn center_session(&self) -> Option<&TerminalSession> {
        let shown = self.screen == Screen::Chat && self.error.is_none();
        self.agent_terminal(self.selected().filter(|_| shown)?)
    }

    pub(crate) fn terminal_state(&self, conversation: &Conversation) -> Option<TerminalState> {
        let thread = self.terminal_thread(conversation)?;
        let running = self.agent_terminals.threads.get(&conversation.id);
        Some(match (running, thread.end) {
            (Some(running), _) if !running.ended => TerminalState::Running,
            (Some(running), _) if running.session.failed_to_start() => TerminalState::Failed,
            (_, Some(TerminalEnd::Code(1..))) => TerminalState::Failed,
            _ => TerminalState::Exited,
        })
    }

    /// The agent of the terminal chosen in the empty thread.
    pub fn chosen_terminal(&self) -> Option<&TerminalAgent> {
        self.agent_terminals.catalog.agent(self.draft()?.terminal.as_deref()?)
    }

    /// The name of an agent of the terminal, or its id if it is not there any more.
    pub(crate) fn terminal_name<'a>(&'a self, id: &'a str) -> &'a str {
        self.agent_terminals.catalog.agent(id).map_or(id, |agent| &agent.name)
    }

    pub(crate) fn agent_starts(&self) -> bool {
        self.agent_terminals.starting
    }

    /// The mark of an agent of the terminal.
    pub(crate) fn terminal_mark(agent: &str) -> Icon {
        if agent == CLAUDE { Icon::Claude } else { Icon::Shell }
    }

    /// Whether the agent of `id` can be asked to stop; `None`: it does not run.
    pub(crate) fn can_stop(&self, id: &str) -> Option<bool> {
        let running = self.agent_terminals.threads.get(id)?;
        (!running.ended).then_some(!running.stopping)
    }

    pub(crate) fn agent_event(&mut self, event: Event) -> Task<Message> {
        match event {
            Event::Start => return self.start_agent(),
            Event::Started(result) => {
                self.agent_terminals.starting = false;
                match result {
                    Ok(started) => return self.agent_started(*started),
                    Err(error) => {
                        self.notice = Some(error);
                        return self.agent_ended(false);
                    }
                }
            }
            Event::Restart { thread, resumes } => return self.restart_agent(thread, resumes),
            Event::Restarted { thread, result } => {
                self.agent_terminals.restarting.retain(|id| *id != thread);
                match result {
                    Ok(started) => {
                        let (conversation, launch) = *started;
                        self.notice = None;
                        return self.run_terminal(&conversation, launch);
                    }
                    Err(error) => {
                        self.notice = Some(error);
                        return self.agent_ended(false);
                    }
                }
            }
            Event::Stop(thread) => {
                if let Some(running) = self.agent_terminals.threads.get_mut(&thread)
                    && !running.ended
                    && !running.stopping
                    && let Some(stopper) = running.session.stopper()
                {
                    running.stopping = true;
                    // Its terminal tells when it ends. Stored now: the app may close before that.
                    let stop = Task::future(crate::off_thread(move || stopper.stop(GRACE))).discard();
                    return Task::batch([stop, self.store_end(thread, TerminalEnd::Stopped)]);
                }
            }
            Event::Stored => {
                self.agent_terminals.storing -= 1;
                if self.closing {
                    return self.request_close();
                }
            }
        }
        Task::none()
    }

    /// Creates the thread of the agent chosen in the empty one, if it can run.
    fn start_agent(&mut self) -> Task<Message> {
        if self.agent_terminals.starting || self.close.is_some() || self.is_switching() {
            return Task::none();
        }
        let Some(id) = self.draft().and_then(|draft| draft.terminal.clone()) else {
            return Task::none();
        };
        self.agent_terminals.load();
        let Some(agent) = self.agent_terminals.catalog.agent(&id).cloned() else {
            self.notice = Some(gone(&id));
            return Task::none();
        };
        let Some(core) = self.core.clone() else {
            return Task::none();
        };
        let project = self.selected_project.clone();
        let repository = self.draft().and_then(|draft| draft.repository.as_ref());
        let folder = repository.map(|repository| repository.path.clone());
        self.choices.close();
        self.agent_terminals.starting = true;
        Task::perform(
            async move { core.start_terminal(&agent, project, folder).await },
            |result| {
                let result = result.map(Box::new).map_err(|error| error.to_string());
                Message::AgentTerminal(Event::Started(result))
            },
        )
    }

    /// The thread is there: it opens with its terminal.
    fn agent_started(&mut self, (conversation, launch): (Conversation, Launch)) -> Task<Message> {
        self.draft = Some(Draft::default());
        self.notice = None;
        self.screen = Screen::Chat;
        self.side.adopt(&conversation.id);
        let shown = self.show_conversation(conversation.clone());
        let run = self.run_terminal(&conversation, launch);
        let list = self.core.clone().map(|core| {
            Task::perform(crate::load_sidebar(core), Message::SidebarLoaded)
        });
        Task::batch([shown, run].into_iter().chain(list))
    }

    /// The app is stopping what runs, to close.
    fn is_leaving(&self) -> bool {
        matches!(self.close, Some(close_dialog::Step::Stopping(_) | close_dialog::Step::Stopped(_)))
    }

    /// Starts the terminal of a thread; if it is the open one, it has the keyboard.
    fn run_terminal(&mut self, conversation: &Conversation, launch: Launch) -> Task<Message> {
        // Nobody would stop it.
        if self.is_leaving() {
            return self.agent_ended(false);
        }
        let id = conversation.id.clone();
        let options = SessionOptions {
            shell: launch.program.display().to_string(),
            args: launch.args,
            cwd: launch.folder,
            environment: Environment {
                set: vec![("PATH".into(), launch.path)],
                removed: INHERITED_ENV.map(str::to_owned).into(),
            },
            config: self.terminal_config(),
            ..SessionOptions::default()
        };
        let (mut session, output) = TerminalSession::spawn(options);
        session.set_focused(false);
        let ended = session.failed_to_start();
        if let Some(terminal) = &conversation.terminal {
            self.agent_terminals.known.insert(id.clone(), terminal.clone());
        }
        self.agent_terminals.threads.insert(id.clone(), Running { session, stopping: false, ended });
        self.attention.touch(&id);
        let put_back = self.put_back(&id);
        let shown = self.selected() == Some(id.as_str()) && self.close.is_none();
        let focus = shown.then(|| self.focus_center());
        let tasks = [Some(output.map(Message::Terminal)), put_back, focus];
        Task::batch(tasks.into_iter().flatten())
    }

    fn restart_agent(&mut self, thread: String, resumes: bool) -> Task<Message> {
        let agents = &mut self.agent_terminals;
        let runs = agents.threads.get(&thread).is_some_and(|running| !running.ended);
        if runs || agents.restarting.contains(&thread) || self.close.is_some() {
            return Task::none();
        }
        agents.load();
        let Some((core, conversation)) = self.core.clone().zip(self.known(&thread)) else {
            return Task::none();
        };
        let Some(id) = self.terminal_thread(conversation).map(|terminal| terminal.agent.clone()) else {
            return Task::none();
        };
        let Some(agent) = self.agent_terminals.catalog.agent(&id).cloned() else {
            self.notice = Some(gone(&id));
            return Task::none();
        };
        self.agent_terminals.restarting.push(thread.clone());
        Task::perform(
            async move {
                let result = core.restart_terminal(&agent, thread.clone(), resumes).await;
                (thread, result.map(Box::new).map_err(|error| error.to_string()))
            },
            |(thread, result)| Message::AgentTerminal(Event::Restarted { thread, result }),
        )
    }

    /// Gives the keyboard to the terminal in the center, and only to it.
    pub(crate) fn focus_center(&mut self) -> Task<Message> {
        let Some(thread) = self.selected().map(str::to_owned) else {
            return Task::none();
        };
        if !self.agent_terminals.threads.contains_key(&thread) {
            return Task::none();
        }
        let unfocus = self.release_keyboard();
        if let Some(running) = self.agent_terminals.threads.get_mut(&thread) {
            running.session.set_focused(true);
        }
        unfocus
    }

    /// The terminal `session` was updated: if its agent ended, the thread says how and it is stored.
    pub(crate) fn follow_agent(&mut self, session: SessionId) -> Option<Task<Message>> {
        let mut threads = self.agent_terminals.threads.iter_mut();
        let (id, running) = threads.find(|(_, running)| running.session.id() == session)?;
        let code = running.session.exit_code().filter(|_| !running.ended)?;
        running.ended = true;
        let end = if running.stopping { TerminalEnd::Stopped } else { TerminalEnd::Code(code) };
        let id = id.clone();
        self.attention.touch(&id);
        // The app ended it: nothing stored says so.
        if self.is_leaving() {
            return Some(self.agent_ended(false));
        }
        if let Some(known) = self.agent_terminals.known.get_mut(&id) {
            known.end = Some(end);
        }
        // One that was asked to stop has it stored since then.
        let store = if end == TerminalEnd::Stopped { Task::none() } else { self.store_end(id, end) };
        Some(Task::batch([store, self.agent_ended(false)]))
    }

    fn store_end(&mut self, thread: String, end: TerminalEnd) -> Task<Message> {
        let Some(core) = self.core.clone() else {
            return Task::none();
        };
        self.agent_terminals.storing += 1;
        Task::perform(
            async move {
                if let Err(error) = core.end_terminal(thread, end).await {
                    eprintln!("Could not store how an agent ended: {error}");
                }
            },
            |()| Message::AgentTerminal(Event::Stored),
        )
    }

    /// In the place of the message field of the empty thread: what is chosen, and `Start`.
    pub(crate) fn start_view<'a>(&'a self, agent: &'a TerminalAgent) -> Element<'a, Message> {
        let p = self.palette;
        let starting = self.agent_terminals.starting;
        let chosen = self.draft().and_then(|draft| draft.terminal_since).filter(|_| self.moves());
        let words = text(note(&agent.name)).size(14).color(p.muted_foreground);
        let words = container(motion::pop(words, chosen)).height(2.0 * 14.0 * crate::BODY_LINE);
        let spinner = starting.then(|| ring::spinner(12.0, p.primary_foreground, self.moves()));
        let start = button(row![spinner, text(START).size(13)].spacing(6).align_y(Center))
            .padding([6, 14])
            .style(styles::primary(p))
            .on_press_maybe((!starting).then_some(Message::AgentTerminal(Event::Start)));
        let start = motion::pop(container(start).id(START_BUTTON), chosen);
        let controls = row![space::horizontal(), self.model_view(), start].spacing(8).align_y(Center);
        let fill = self.has_haze().then(|| self.composer_haze_fill());
        container(column![words, controls].spacing(8))
            .id("composer")
            .padding(12)
            .width(Fill)
            .style(styles::composer_card(p, fill))
            .into()
    }

    /// The thread of an agent of the terminal: its terminal, and under it how it ended.
    pub(crate) fn agent_view<'a>(&'a self, chat: &'a Chat, banners: Vec<&'a str>) -> Element<'a, Message> {
        let p = self.palette;
        let conversation = &chat.conversation;
        let running = self.agent_terminals.threads.get(&conversation.id);
        let ended = running.is_none_or(|running| running.ended);
        let banners = banners.into_iter().map(|banner| crate::banner_view(p, banner));
        let banners = crate::centered(column(banners).spacing(12));
        let end = self.end_view(conversation, running);
        let Some(running) = running else {
            let end = container(end).center(Fill);
            return self.beside_card(column![banners, end].spacing(12));
        };
        let screen = terminal_view(&running.session).map(Message::Terminal);
        let screen = container(screen).id(SCREEN).width(Fill).height(Fill);
        let end = container(end).padding([8, 0]).center_x(Fill);
        self.beside_card(column![banners, screen, motion::unfold(end, ended, self.moves())])
    }

    /// `Exited with code 1`, `Restart`, and `Resume` if it left a session.
    fn end_view<'a>(&self, conversation: &'a Conversation, running: Option<&Running>) -> Element<'a, Message> {
        let p = self.palette;
        let thread = self.terminal_thread(conversation);
        let words = match thread.and_then(|thread| thread.end) {
            _ if running.is_some_and(|running| running.session.failed_to_start()) => NOT_STARTED.to_owned(),
            Some(TerminalEnd::Code(code)) => exited(code),
            Some(TerminalEnd::Stopped) => STOPPED.to_owned(),
            // While it runs this is folded.
            None => STOPPED_WITH_APP.to_owned(),
        };
        let resumes = thread.is_some_and(|thread| {
            thread.session.is_some() && terminal_agents::resumes(&thread.agent)
        });
        let busy = self.agent_terminals.restarting.contains(&conversation.id);
        let choice = |label, resumes| {
            let event = Event::Restart { thread: conversation.id.clone(), resumes };
            button(text(label).size(12))
                .padding([4, 10])
                .on_press_maybe((!busy).then_some(Message::AgentTerminal(event)))
        };
        let failed = matches!(thread.and_then(|thread| thread.end), Some(TerminalEnd::Code(1..)));
        let mark = failed.then(|| icon(Icon::Failed, 13.0, p.failed));
        let resume = resumes.then(|| choice(RESUME, true).style(styles::primary(p)));
        let words = row![mark, text(words).size(13).color(p.muted_foreground)].spacing(6).align_y(Center);
        container(row![words, resume, choice(RESTART, false).style(styles::outline(p))].spacing(12).align_y(Center))
            .id(END)
            .into()
    }

    /// Since when the empty thread has an agent of the terminal chosen.
    pub(crate) fn choose_terminal(&mut self, id: Option<String>) {
        if let Some(draft) = &mut self.draft {
            draft.terminal_since = (id.is_some() && id != draft.terminal).then(Instant::now);
            draft.terminal = id;
        }
    }
}
