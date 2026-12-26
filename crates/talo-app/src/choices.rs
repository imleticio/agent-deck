//! What is chosen for a thread under its message field (HU #33): the model and its effort,
//! and how much the agent may do without asking (HU #34).

use std::collections::{HashMap, HashSet};

use iced::widget::{
    button, column, container, operation, row, rule, scrollable, space, text, text_input,
};
use iced::{Center, Element, Fill, Task};
use talo_core::Core;
use talo_core::agents::{claude, opencode};
use talo_core::models::Message as ChatMessage;
use talo_core::agents::{AgentModel, AgentModelChoice, PermissionLevel};

use crate::agent_terminals::GROUP;
use crate::effort_bar::effort_bar;
use crate::motion;
use crate::icons::{Icon, icon};
use crate::popover::{Key, popover};
use crate::{App, Message, Screen, Sidebar, background, styles, theme};

pub const SEARCH_MODELS: &str = "Search models";
pub const NO_MODELS: &str = "No models found";
pub const LOADING_MODELS: &str = "Loading models…";
pub const NOT_LOADED: &str = "Could not load models";
pub const RETRY: &str = "Retry";
/// The older models, folded until it is chosen.
pub const SHOW_MORE: &str = "Show more";
pub const EFFORT: &str = "Reasoning";
pub const DEFAULT_EFFORT: &str = "Default effort";
pub const USE_DEFAULT: &str = "Use default";
/// The ends of the bar.
pub const FASTER: &str = "Faster";
pub const SMARTER: &str = "Smarter";
/// In the place of the bar.
pub const NO_MODEL: &str = "Choose a model to set how much it thinks.";
pub const NO_EFFORT: &str = "This model has no levels.";
/// Under the permission levels.
pub const RULES: &str = "Rules in your Claude Code settings still apply.";

/// The ids of the search field and of the options.
pub const SEARCH: &str = "menu-search";
const OPTIONS: &str = "menu-options";
/// The id of the bar.
pub const EFFORT_BAR: &str = "effort-bar";

const ITEM: f32 = 32.0;
/// An option with its description.
const DESCRIBED: f32 = 44.0;
/// How much of a long list is seen.
const SEEN: f32 = 9.0 * ITEM;
/// The models and their effort: the same whatever is found, so nothing moves while searching.
const PANEL: f32 = SEEN + 44.0;
/// The options with a shortcut: Cmd+1 to Cmd+9.
const DIGITS: usize = 9;

/// A control under the message field, with its menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Control {
    /// With its effort.
    Model,
    Permission,
}

/// An option of a menu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Pick {
    /// `None`: the agent's own.
    Model(Option<String>),
    /// An agent that runs in a terminal in the place of a chat (HU #4).
    Terminal(String),
    /// Unfolds the older models.
    More,
    /// It leaves the menu open.
    Effort(Option<String>),
    Permission(PermissionLevel),
}

#[derive(Debug, Clone)]
pub enum Event {
    /// A click on a control, or Cmd+Shift+M: open its menu, or close it.
    Toggle(Control),
    /// With the menu open.
    Key(Key),
    Search(String),
    Pick(Pick),
    Retry,
    /// An agent gave its models, or did not.
    Models {
        agent: &'static str,
        models: Option<Vec<AgentModel>>,
    },
    /// The choices of some threads were stored, or why not.
    Stored(Result<(), String>),
}

#[derive(Debug)]
struct Menu {
    control: Control,
    query: String,
    /// The older models are unfolded.
    all: bool,
    /// The option that Enter chooses.
    marked: usize,
}

#[derive(Debug)]
enum Models {
    Loading,
    Known(Vec<AgentModel>),
    Unknown,
}

/// What was chosen for a thread since the app started; `None`: nothing.
#[derive(Debug, Clone, Default)]
struct Chosen {
    model: Option<Option<AgentModelChoice>>,
    permission: Option<PermissionLevel>,
}

#[derive(Debug, Default)]
pub(crate) struct Choices {
    menu: Option<Menu>,
    /// By agent.
    models: HashMap<&'static str, Models>,
    /// By thread: a list loaded later could have been read before they were stored.
    chosen: HashMap<String, Chosen>,
    /// The ones not stored yet. They are written one after another and as they are then, so the last
    /// choice always wins.
    unsaved: HashSet<String>,
    storing: bool,
}

impl Choices {
    pub(crate) fn is_open(&self) -> bool {
        self.menu.is_some()
    }

    pub(crate) fn close(&mut self) {
        self.menu = None;
    }

    pub(crate) fn is_storing(&self) -> bool {
        self.storing
    }

    pub(crate) fn forget(&mut self, id: &str) {
        self.chosen.remove(id);
        self.unsaved.remove(id);
    }

    /// Puts the new choices in a list just loaded.
    pub(crate) fn apply(&self, sidebar: &mut Sidebar) {
        for conversation in sidebar.conversations_mut() {
            let Some(chosen) = self.chosen.get(&conversation.id) else {
                continue;
            };
            if let Some(model) = &chosen.model {
                conversation.model.clone_from(model);
            }
            if let Some(level) = chosen.permission {
                conversation.permission = level;
            }
        }
    }
}

/// A level of effort as shown; one that is not known, as it is.
pub fn effort_name(level: &str) -> &str {
    match level {
        "low" => "Low",
        "medium" => "Medium",
        "high" => "High",
        "xhigh" => "Extra high",
        "max" => "Max",
        other => other,
    }
}

/// The name of a model of Claude from its id, as in its list: `claude-opus-5-5` is `Opus 5.5`. Any
/// other id, as it is.
pub fn model_name(id: &str) -> String {
    let known = || {
        let parts = id.strip_prefix("claude-")?.split('[').next()?.split('-');
        let (mut family, mut version) = (None, Vec::new());
        for part in parts {
            if part.is_empty() || !part.chars().all(|char| char.is_ascii_alphanumeric()) {
                return None;
            }
            match part.parse::<u32>() {
                // The day it came out.
                Ok(_) if part.len() == 8 => {}
                Ok(_) => version.push(part),
                Err(_) if family.is_none() => family = Some(part),
                Err(_) => return None,
            }
        }
        let family = family.filter(|_| !version.is_empty())?;
        let (first, rest) = family.split_at(1);
        Some(format!("{}{rest} {}", first.to_uppercase(), version.join(".")))
    };
    known().unwrap_or_else(|| id.to_owned())
}

impl App {
    /// The agent of what is open, as talo-core takes it.
    pub(crate) fn agent_id(&self) -> Option<&str> {
        self.chat.as_ref()?.conversation.agent_id.as_deref()
    }

    /// The model of what is open: its messages are sent with it. `None`: the agent's own.
    pub fn model(&self) -> Option<&AgentModelChoice> {
        match (&self.chat, self.draft()) {
            (Some(chat), _) => chat.conversation.model.as_ref(),
            (None, Some(_)) if self.chosen_terminal().is_some() => None,
            (None, Some(draft)) => match &draft.model {
                Some(model) => model.as_ref(),
                // A new thread starts with the last choice.
                None => {
                    let agent = self.core.as_ref()?.agents().id_of(None);
                    self.chat_background.last_models.get(agent)
                }
            },
            (None, None) => None,
        }
    }

    /// The models of the agent of what is open; empty if they are not known.
    fn models(&self) -> &[AgentModel] {
        match self.list() {
            Some(Models::Known(models)) => models,
            _ => &[],
        }
    }

    fn list(&self) -> Option<&Models> {
        let agent = self.core.as_ref()?.agents().id_of(self.agent_id());
        self.choices.models.get(agent)
    }

    /// The levels of effort of the model of what is open, in the agent's order.
    pub fn effort_levels(&self) -> &[String] {
        self.model().map_or(&[], |choice| self.levels(&choice.model_id))
    }

    /// The levels of effort of the model `id`.
    fn levels(&self, id: &str) -> &[String] {
        let model = self.models().iter().find(|model| model.model_id == id);
        model.map_or(&[], |model| &model.variants)
    }

    /// `Claude default`, or the chosen model; `None` if this agent has no control for it.
    pub fn model_label(&self) -> Option<String> {
        if let Some(agent) = self.chosen_terminal() {
            return Some(agent.name.clone());
        }
        let agents = self.core.as_ref()?.agents();
        if self.is_terminal() || !agents.picks_models(self.agent_id()) || (self.chat.is_none() && self.draft.is_none()) {
            return None;
        }
        Some(match self.model() {
            None => format!("{} default", agents.name_of(self.agent_id())),
            Some(choice) => {
                let known = |model: &&AgentModel| model.model_id == choice.model_id;
                let model = self.models().iter().find(known);
                model.map_or(&choice.model_id, |model| &model.name).clone()
            }
        })
    }

    /// Who wrote a reply of what is open: its model, or its agent if that is not known.
    pub fn writer(&self, message: &ChatMessage) -> String {
        let agent = || self.core.as_ref().map(|core| core.agents().name_of(self.agent_id()));
        match &message.model_id {
            Some(id) => model_name(id),
            None => agent().unwrap_or_default().to_owned(),
        }
    }

    /// Over a reply: the mark of its agent and [`App::writer`].
    /// Who wrote `message`; its mark breathes and its name shines while it `works` on it.
    pub(crate) fn writer_view(&self, message: &ChatMessage, works: bool) -> Element<'_, Message> {
        let p = self.palette;
        let name = text(self.writer(message)).size(12);
        let shines = works && self.moves();
        let name = motion::shimmer(name, p.muted_foreground, p.foreground, shines);
        let mark = self.model_mark().map(|mark| {
            let color = self.mark_color(mark);
            motion::breath(mark, 14.0, color, works, self.moves())
        });
        container(row![mark, name].spacing(6).align_y(Center))
            .id("writer")
            .into()
    }

    /// The mark of the agent of what is open, next to its models and its replies; `None` if it has
    /// none.
    pub fn model_mark(&self) -> Option<Icon> {
        self.agent_mark(self.agent_id())
    }

    /// The mark of an agent; a thread without one starts with the agent of new threads.
    pub fn agent_mark(&self, agent: Option<&str>) -> Option<Icon> {
        match self.core.as_ref()?.agents().id_of(agent) {
            claude::PROVIDER => Some(Icon::Claude),
            opencode::PROVIDER => Some(Icon::OpenCode),
            _ => None,
        }
    }

    fn mark_view(&self) -> Option<Element<'_, Message>> {
        if let Some(agent) = self.chosen_terminal() {
            let mark = Self::terminal_mark(&agent.id);
            return Some(icon(mark, 14.0, self.mark_color(mark)));
        }
        self.agent_mark_view(self.agent_id())
    }

    pub(crate) fn agent_mark_view<'a>(&self, agent: Option<&str>) -> Option<Element<'a, Message>> {
        let mark = self.agent_mark(agent)?;
        Some(icon(mark, 14.0, self.mark_color(mark)))
    }

    pub(crate) fn mark_color(&self, mark: Icon) -> iced::Color {
        match mark {
            Icon::Claude => theme::CLAUDE,
            _ => self.palette.muted_foreground,
        }
    }

    /// `Default effort`, or the chosen level; `None` if the model has none.
    pub fn effort_label(&self) -> Option<&str> {
        self.model_label()?;
        let choice = self.model()?;
        match &choice.variant {
            Some(level) => Some(effort_name(level)),
            None if self.levels(&choice.model_id).is_empty() => None,
            None => Some(DEFAULT_EFFORT),
        }
    }

    /// What the agent of what is open may do without asking: its messages are sent with it. `None`
    /// if it cannot enforce any level, so there is no control for it.
    pub fn permission(&self) -> Option<PermissionLevel> {
        let terminal = self.is_terminal() || self.chosen_terminal().is_some();
        if terminal || self.permission_levels().is_empty() {
            return None;
        }
        match (&self.chat, self.draft()) {
            (Some(chat), _) => Some(chat.conversation.permission),
            (None, Some(draft)) => {
                Some(draft.permission.unwrap_or(self.chat_background.permission))
            }
            (None, None) => None,
        }
    }

    /// The levels that the agent of what is open can enforce.
    fn permission_levels(&self) -> &'static [PermissionLevel] {
        let core = self.core.as_ref();
        core.map_or(&[], |core| core.agents().permission_levels(self.agent_id()))
    }

    /// The open menu.
    pub fn open_menu(&self) -> Option<Control> {
        self.choices.menu.as_ref().map(|menu| menu.control)
    }

    /// The options of the open menu, as shown.
    pub fn menu_options(&self) -> Vec<String> {
        let options = self.options().into_iter();
        options.map(|(label, _)| label).collect()
    }

    /// The label of the option that Enter chooses.
    pub fn marked_option(&self) -> Option<String> {
        let marked = self.choices.menu.as_ref()?.marked;
        self.menu_options().into_iter().nth(marked)
    }

    fn options(&self) -> Vec<(String, Pick)> {
        let (Some(menu), Some(core)) = (&self.choices.menu, &self.core) else {
            return Vec::new();
        };
        match menu.control {
            Control::Model => {
                let default = format!("{} default", core.agents().name_of(self.agent_id()));
                let query = menu.query.trim().to_lowercase();
                let found = |text: &str| text.to_lowercase().contains(&query);
                let folded = query.is_empty()
                    && !menu.all
                    && self.models().iter().any(|model| model.older);
                let models = self
                    .models()
                    .iter()
                    .filter(|model| !(folded && model.older))
                    .filter(|model| found(&model.name) || found(&model.model_id))
                    .map(|model| {
                        let pick = Pick::Model(Some(model.model_id.clone()));
                        (model.name.clone(), pick)
                    });
                let default = found(&default).then_some((default, Pick::Model(None)));
                let more = folded.then(|| (SHOW_MORE.to_owned(), Pick::More));
                // A chat does not turn into one of these.
                let terminals = self.agent_terminals.catalog().agents.iter().filter(|_| self.chat.is_none());
                let terminals = terminals
                    .filter(|agent| found(&agent.name) || found(&agent.id))
                    .map(|agent| (agent.name.clone(), Pick::Terminal(agent.id.clone())));
                default.into_iter().chain(models).chain(more).chain(terminals).collect()
            }
            Control::Permission => {
                let levels = self.permission_levels().iter();
                levels
                    .map(|level| (level.to_string(), Pick::Permission(*level)))
                    .collect()
            }
        }
    }

    /// The option in use.
    fn current(&self, control: Control) -> Pick {
        match (control, self.chosen_terminal()) {
            (Control::Model, Some(agent)) => Pick::Terminal(agent.id.clone()),
            (Control::Model, None) => Pick::Model(self.model().map(|choice| choice.model_id.clone())),
            (Control::Permission, _) => Pick::Permission(self.permission().unwrap_or_default()),
        }
    }

    /// Marks the option in use, unfolded if it is an older model, or the first one.
    fn mark_current(&mut self) {
        let Some(control) = self.open_menu() else {
            return;
        };
        let current = self.current(control);
        let older = |model: &AgentModel| {
            model.older && current == Pick::Model(Some(model.model_id.clone()))
        };
        if self.models().iter().any(older)
            && let Some(menu) = &mut self.choices.menu
        {
            menu.all = true;
        }
        let place = self.options().iter().position(|(_, pick)| *pick == current);
        if let Some(menu) = &mut self.choices.menu {
            menu.marked = place.unwrap_or(0);
        }
    }

    pub(crate) fn choose(&mut self, event: Event) -> Task<Message> {
        match event {
            Event::Toggle(control) => {
                if self.open_menu() == Some(control) {
                    return self.close_menu();
                }
                let shown = match control {
                    Control::Model => self.model_label().is_some(),
                    Control::Permission => self.permission().is_some(),
                };
                if !shown || !self.can_choose() {
                    return Task::none();
                }
                self.projects.close();
                self.agent_terminals.load();
                self.choices.menu = Some(Menu {
                    control,
                    query: String::new(),
                    all: false,
                    marked: 0,
                });
                self.mark_current();
                for session in self.sessions_mut() {
                    session.set_focused(false);
                }
                let load = if control == Control::Model && self.list().is_none() {
                    self.load_models()
                } else {
                    Task::none()
                };
                return Task::batch([load, operation::focus(SEARCH), self.show_marked()]);
            }
            Event::Key(Key::Escape) => return self.close_menu(),
            Event::Key(Key::Enter) => {
                let marked = self.choices.menu.as_ref().map_or(0, |menu| menu.marked);
                if let Some((_, pick)) = self.options().into_iter().nth(marked) {
                    return self.pick(pick);
                }
            }
            Event::Key(Key::Digit(digit)) => {
                let model = self.open_menu() == Some(Control::Model) && digit <= DIGITS;
                let option = self.options().into_iter().nth(digit - 1);
                if let Some((_, pick @ (Pick::Model(_) | Pick::Terminal(_)))) = option.filter(|_| model) {
                    return self.pick(pick);
                }
            }
            Event::Key(key @ (Key::Left | Key::Right)) => {
                if let Some(level) = self.next_level(key == Key::Right) {
                    return self.pick(Pick::Effort(level));
                }
            }
            Event::Key(key) => {
                let last = self.options().len().saturating_sub(1);
                if let Some(menu) = &mut self.choices.menu {
                    menu.marked = match key {
                        Key::Up => menu.marked.saturating_sub(1),
                        _ => (menu.marked + 1).min(last),
                    };
                    return self.show_marked();
                }
            }
            Event::Search(query) => {
                if let Some(menu) = &mut self.choices.menu {
                    menu.query = query;
                    menu.marked = 0;
                    return self.show_marked();
                }
            }
            Event::Pick(pick) => return self.pick(pick),
            Event::Retry => return self.load_models(),
            Event::Models { agent, models } => {
                let list = models.map_or(Models::Unknown, Models::Known);
                self.choices.models.insert(agent, list);
                self.mark_current();
                return self.show_marked();
            }
            Event::Stored(result) => {
                self.choices.storing = false;
                if result.is_err() {
                    self.sidebar_error = Some(background::NOT_SAVED.to_owned());
                }
                let more = self.store_choices();
                if more.is_none() && self.closing {
                    return self.request_close();
                }
                return more.unwrap_or_else(Task::none);
            }
        }
        Task::none()
    }

    /// The level next to the one in use, up or down; under the first one is the model's own.
    fn next_level(&self, up: bool) -> Option<Option<String>> {
        let levels = self.effort_levels();
        let place = self.effort_place();
        let next = match (place, up) {
            (None, true) => Some(0),
            (None, false) => return None,
            (Some(place), true) => Some(place + 1),
            (Some(place), false) => place.checked_sub(1),
        };
        match next {
            Some(next) => levels.get(next).cloned().map(Some),
            None => Some(None),
        }
    }

    /// Where the level in use is among those of its model.
    fn effort_place(&self) -> Option<usize> {
        let level = self.model()?.variant.as_ref()?;
        self.effort_levels().iter().position(|each| each == level)
    }

    /// Whether the message field and its controls are in use.
    fn can_choose(&self) -> bool {
        // Without the agent of the chats the ones of the terminal are there all the same.
        let draft = self.core.is_some() && self.draft().is_some() && !self.agent_starts();
        (self.composer_enabled() || draft) && self.screen == Screen::Chat && !self.has_dialog()
    }

    /// Closes the menu of what is not on screen any more; `before`: the thread that was.
    pub(crate) fn leave_menu(&mut self, before: Option<&str>) {
        if !self.can_choose() || self.selected() != before {
            self.choices.menu = None;
        }
    }

    /// Closes the menu; the message field, with its text, has the keyboard again.
    pub(crate) fn close_menu(&mut self) -> Task<Message> {
        match self.choices.menu.take() {
            Some(_) => operation::focus(crate::FIELD),
            None => Task::none(),
        }
    }

    /// Scrolls the options to the marked one.
    fn show_marked(&self) -> Task<Message> {
        let Some(menu) = &self.choices.menu else {
            return Task::none();
        };
        let heading = matches!(self.options().get(menu.marked), Some((_, Pick::Terminal(_))));
        let place = menu.marked + usize::from(heading);
        let y = (place as f32 * ITEM - (SEEN - ITEM) / 2.0).max(0.0);
        operation::scroll_to(OPTIONS, scrollable::AbsoluteOffset { x: 0.0, y })
    }

    /// Asks the agent of what is open for its models, unless it is being asked.
    pub(crate) fn load_models(&mut self) -> Task<Message> {
        let id = self.agent_id().map(str::to_owned);
        let Some(core) = self.core.clone() else {
            return Task::none();
        };
        let agent = core.agents().id_of(id.as_deref());
        if !core.agents().picks_models(id.as_deref())
            || matches!(self.choices.models.get(agent), Some(Models::Loading))
        {
            return Task::none();
        }
        self.choices.models.insert(agent, Models::Loading);
        Task::perform(
            async move { core.agents().models_of(Some(agent)).await.ok() },
            move |models| Message::Choices(Event::Models { agent, models }),
        )
    }

    fn pick(&mut self, pick: Pick) -> Task<Message> {
        if let Pick::Effort(level) = pick {
            let Some(choice) = self.model().cloned() else {
                return Task::none();
            };
            let chosen = self.choose_model(Some(AgentModelChoice {
                variant: level,
                ..choice
            }));
            // The click on the bar took the keyboard from the search.
            let focus = self.choices.menu.as_ref().map(|_| operation::focus(SEARCH));
            return Task::batch(focus.into_iter().chain([chosen]));
        }
        if pick == Pick::More {
            let place = self.options().iter().position(|(_, pick)| *pick == Pick::More);
            if let Some(menu) = &mut self.choices.menu {
                menu.all = true;
                // The first of the older ones is there now.
                menu.marked = place.unwrap_or(menu.marked);
            }
            return Task::batch([operation::focus(SEARCH), self.show_marked()]);
        }
        let close = self.close_menu();
        let model = match pick {
            Pick::Effort(_) | Pick::More => return close,
            Pick::Terminal(id) => {
                self.choose_terminal(Some(id));
                return close;
            }
            Pick::Permission(level) => {
                return Task::batch([close, self.choose_permission(level)]);
            }
            Pick::Model(None) => None,
            Pick::Model(Some(id)) => {
                let models = self.models();
                let Some(model) = models.iter().find(|model| model.model_id == id) else {
                    return close;
                };
                let kept = self.model().and_then(|choice| choice.variant.clone());
                Some(AgentModelChoice {
                    provider_id: model.provider_id.clone(),
                    model_id: id,
                    variant: kept.filter(|level| model.variants.contains(level)),
                })
            }
        };
        Task::batch([close, self.choose_model(model)])
    }

    /// Sets the model of what is open from its next message on, and of the threads started later.
    fn choose_model(&mut self, model: Option<AgentModelChoice>) -> Task<Message> {
        let Some(core) = &self.core else {
            return Task::none();
        };
        let agent = core.agents().id_of(self.agent_id());
        let stored = if let Some(chat) = &mut self.chat {
            let id = chat.conversation.id.clone();
            chat.conversation.model.clone_from(&model);
            let chosen = self.choices.chosen.entry(id.clone()).or_default();
            chosen.model = Some(model.clone());
            self.store_choice(id)
        } else {
            if let Some(draft) = &mut self.draft {
                draft.model = Some(model.clone());
            }
            self.choose_terminal(None);
            None
        };
        let last = self.change_background(|preference| {
            match model {
                Some(model) => preference.last_models.insert(agent.to_owned(), model),
                None => preference.last_models.remove(agent),
            };
        });
        Task::batch(stored.into_iter().chain([last]))
    }

    /// Sets the level of what is open from its next message on. Only Settings changes the one of the
    /// threads started later.
    fn choose_permission(&mut self, level: PermissionLevel) -> Task<Message> {
        if !self.permission_levels().contains(&level) {
            return Task::none();
        }
        if let Some(chat) = &mut self.chat {
            let id = chat.conversation.id.clone();
            chat.conversation.permission = level;
            self.choices.chosen.entry(id.clone()).or_default().permission = Some(level);
            return self.store_choice(id).unwrap_or_else(Task::none);
        }
        if let Some(draft) = &mut self.draft {
            draft.permission = Some(level);
        }
        Task::none()
    }

    /// Shows in the list, and stores, what was just chosen for a thread.
    fn store_choice(&mut self, id: String) -> Option<Task<Message>> {
        self.choices.apply(&mut self.sidebar);
        self.choices.unsaved.insert(id);
        self.store_choices()
    }

    /// Stores the choices of the threads, unless a write is running: then they go after it.
    fn store_choices(&mut self) -> Option<Task<Message>> {
        let choices = &mut self.choices;
        if choices.storing || choices.unsaved.is_empty() {
            return None;
        }
        let core = self.core.clone()?;
        choices.storing = true;
        let chosen = std::mem::take(&mut choices.unsaved)
            .into_iter()
            .filter_map(|id| Some((choices.chosen.get(&id)?.clone(), id)))
            .collect();
        Some(Task::perform(store(core, chosen), |result| {
            Message::Choices(Event::Stored(result))
        }))
    }

    /// The control of the model and its effort, next to the button that sends.
    pub(crate) fn model_view(&self) -> Option<Element<'_, Message>> {
        let label = self.model_label()?;
        Some(self.control_view(Control::Model, label))
    }

    /// The control of the permission level, at the bottom left of the message field.
    pub(crate) fn level_view(&self) -> Option<Element<'_, Message>> {
        let level = self.permission()?;
        Some(self.control_view(Control::Permission, level.to_string()))
    }

    fn control_view(&self, control: Control, label: String) -> Element<'_, Message> {
        let p = self.palette;
        // It can do harm without a word, so it is always in sight.
        let warns = control == Control::Permission
            && self.permission() == Some(PermissionLevel::FullAccess);
        let color = match control {
            Control::Model => Some(p.foreground),
            Control::Permission => warns.then_some(p.approval),
        };
        let mark = (control == Control::Model).then(|| self.mark_view()).flatten();
        // Only a level that was chosen: the model's own needs no words.
        let chosen = self.model().is_some_and(|choice| choice.variant.is_some());
        let effort = (control == Control::Model && chosen)
            .then(|| self.effort_label())
            .flatten()
            .map(|level| text(level).size(12).color(p.muted_foreground));
        let content = row![
            mark,
            text(label)
                .size(12)
                .wrapping(text::Wrapping::None)
                .color_maybe(color),
            effort,
            icon(Icon::ChevronDown, 12.0, p.muted_foreground),
        ]
        .spacing(6)
        .align_y(Center);
        let press = Message::Choices(Event::Toggle(control));
        let button = button(content)
            .padding([4, 8])
            .style(styles::ghost(p))
            .on_press_maybe(self.can_choose().then_some(press));
        let menu = self.choices.menu.as_ref();
        let menu = menu.filter(|menu| menu.control == control);
        // With something searched, ← and → move in it.
        let sideways = control == Control::Model && menu.is_some_and(|menu| menu.query.is_empty());
        let view = menu.map(|menu| self.menu_view(menu));
        popover(button, view, sideways, |key| Message::Choices(Event::Key(key)))
    }

    fn menu_view(&self, menu: &Menu) -> Element<'_, Message> {
        let p = self.palette;
        let current = self.current(menu.control);
        let options = self.options();
        let found = !options.is_empty();
        let height = match menu.control {
            Control::Permission => DESCRIBED,
            _ => ITEM,
        };
        let terminals = options.iter().position(|(_, pick)| matches!(pick, Pick::Terminal(_)));
        let options = options.into_iter().enumerate().map(|(index, (label, pick))| {
            let check = (pick == current).then(|| icon(Icon::Check, 14.0, p.foreground));
            let name = text(label).size(13).wrapping(text::Wrapping::None);
            let keys = (index < DIGITS).then(|| {
                let keys = text(format!("⌘{}", index + 1)).size(11);
                container(keys).padding([2, 5]).style(styles::keys(p))
            });
            let content = match &pick {
                Pick::Permission(level) => {
                    let description = text(level.description()).size(12).color(p.muted_foreground);
                    let check = check.unwrap_or_else(|| space().width(14).into());
                    row![check, column![name, description]]
                }
                Pick::Model(_) => {
                    let mark = self.agent_mark_view(self.agent_id());
                    row![mark, name, check, space::horizontal(), keys]
                }
                Pick::Terminal(id) => {
                    let mark = Self::terminal_mark(id);
                    row![icon(mark, 14.0, self.mark_color(mark)), name, check, space::horizontal(), keys]
                }
                _ => row![name.color(p.muted_foreground)],
            };
            let option = button(content.spacing(8).align_y(Center).height(Fill))
                .width(Fill)
                .height(height)
                .padding([0, 8])
                .style(styles::menu_item(p, index == menu.marked))
                .on_press(Message::Choices(Event::Pick(pick)));
            let heading = (terminals == Some(index)).then(|| {
                let words = text(GROUP).size(12).color(p.muted_foreground);
                container(words).height(ITEM).padding([0, 8]).align_y(Center)
            });
            column![heading, option].into()
        });
        let note = |words| container(text(words).size(12).color(p.muted_foreground)).padding([6, 8]);
        let mut content = column![].spacing(4);
        if menu.control == Control::Model {
            let search = text_input(SEARCH_MODELS, &menu.query)
                .id(SEARCH)
                .size(13)
                .padding([6, 8])
                .style(styles::answer_field(p))
                .on_input(|query| Message::Choices(Event::Search(query)));
            content = content.push(search);
        }
        let agents = menu.control == Control::Model && self.chat.is_none();
        let warnings = self.agent_terminals.catalog().warnings.iter().filter(|_| agents);
        let warnings = warnings.map(|warning| {
            container(text(warning).size(12).color(p.failed)).padding([6, 8]).into()
        });
        let options = scrollable(column(options.chain(warnings)))
            .id(OPTIONS)
            .style(styles::scrollbar(p));
        content = content.push(container(options).max_height(SEEN));
        if menu.control == Control::Model {
            match self.list() {
                Some(Models::Unknown) => {
                    let retry = button(text(RETRY).size(12))
                        .padding([4, 8])
                        .style(styles::outline(p))
                        .on_press(Message::Choices(Event::Retry));
                    let failed = row![note(NOT_LOADED), space::horizontal(), retry];
                    content = content.push(failed.align_y(Center));
                }
                Some(Models::Known(_)) if !found => content = content.push(note(NO_MODELS)),
                Some(Models::Known(_)) => {}
                Some(Models::Loading) | None => content = content.push(note(LOADING_MODELS)),
            }
        }
        if menu.control == Control::Permission {
            content = content.push(note(RULES));
        }
        let content = match menu.control {
            Control::Permission => row![content.width(330)],
            Control::Model => row![
                content.width(300),
                rule::vertical(1).style(styles::divider(styles::over(p.card, p.border))),
                self.effort_view(),
            ]
            .spacing(4)
            .height(PANEL),
        };
        container(content)
            .id("menu")
            .padding(4)
            .style(styles::menu(p))
            .into()
    }

    /// The effort of the model in use, next to the models.
    fn effort_view(&self) -> Element<'_, Message> {
        let p = self.palette;
        let quiet = |words, size: u32| text(words).size(size).color(p.muted_foreground);
        let levels = self.effort_levels();
        let model = self.model().and_then(|_| self.model_label());
        let header = row![
            quiet(EFFORT, 12),
            space::horizontal(),
            model.map(|name| text(name).size(12).color(p.muted_foreground)),
        ];
        let mut content = column![header].spacing(12).width(230).padding([8, 10]);
        if levels.is_empty() {
            let why = if self.model().is_some() { NO_EFFORT } else { NO_MODEL };
            return content.push(quiet(why, 12)).into();
        }
        let place = self.effort_place();
        let default = place.map(|_| {
            button(text(USE_DEFAULT).size(12))
                .padding(0)
                .style(styles::ghost(p))
                .on_press(Message::Choices(Event::Pick(Pick::Effort(None))))
        });
        let level = self.effort_label().unwrap_or(DEFAULT_EFFORT);
        content = content.push(
            row![text(level).size(15), space::horizontal(), default].align_y(Center),
        );
        let bar = effort_bar(levels.len(), place, p, |stop| {
            Message::Choices(Event::Pick(Pick::Effort(levels.get(stop).cloned())))
        });
        let ends = row![quiet(FASTER, 11), space::horizontal(), quiet(SMARTER, 11)];
        content
            .push(column![container(bar).id(EFFORT_BAR), ends].spacing(6))
            .into()
    }
}

/// Stores every choice, also after one that fails; the first error. A thread that is gone has
/// nothing to store.
async fn store(core: Core, chosen: Vec<(Chosen, String)>) -> Result<(), String> {
    let mut stored = Ok(());
    for (Chosen { model, permission }, id) in chosen {
        let mut results = Vec::new();
        if let Some(level) = permission {
            results.push(core.choose_permission(id.clone(), level).await);
        }
        if let Some(model) = model {
            results.push(core.choose_model(id, model).await);
        }
        for error in results.into_iter().filter_map(Result::err) {
            if error.kind != "not_found" {
                stored = stored.and(Err(error.to_string()));
            }
        }
    }
    stored
}
