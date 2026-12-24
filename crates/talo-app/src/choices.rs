//! What is chosen for a thread under its message field (HU #33): the model and its effort.

use std::collections::{HashMap, HashSet};

use iced::widget::{button, column, container, operation, row, scrollable, space, text, text_input};
use iced::{Center, Element, Fill, Task};
use talo_core::Core;
use talo_core::agents::{AgentModel, AgentModelChoice};

use crate::icons::{Icon, icon};
use crate::popover::{Key, popover};
use crate::{App, Message, Screen, Sidebar, background, styles};

pub const SEARCH_MODELS: &str = "Search models";
pub const NO_MODELS: &str = "No models found";
pub const LOADING_MODELS: &str = "Loading models…";
pub const NOT_LOADED: &str = "Could not load models";
pub const RETRY: &str = "Retry";
pub const DEFAULT_EFFORT: &str = "Default effort";

/// The ids of the search field and of the options.
pub const SEARCH: &str = "menu-search";
const OPTIONS: &str = "menu-options";

const ITEM: f32 = 28.0;
/// How much of a long list is seen.
const SEEN: f32 = 10.0 * ITEM;

/// A control under the message field, with its menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Control {
    Model,
    Effort,
}

/// An option of a menu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Pick {
    /// `None`: the agent's own.
    Model(Option<String>),
    Effort(Option<String>),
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
    /// The option that Enter chooses.
    marked: usize,
}

#[derive(Debug)]
enum Models {
    Loading,
    Known(Vec<AgentModel>),
    Unknown,
}

#[derive(Debug, Default)]
pub(crate) struct Choices {
    menu: Option<Menu>,
    /// By agent.
    models: HashMap<&'static str, Models>,
    /// The threads whose model was chosen since the app started: a list loaded later could have been
    /// read before it was stored.
    chosen: HashMap<String, Option<AgentModelChoice>>,
    /// The ones not stored yet. They are written one after another and as they are then, so the last
    /// choice always wins.
    unsaved: HashSet<String>,
    storing: bool,
}

impl Choices {
    pub(crate) fn is_open(&self) -> bool {
        self.menu.is_some()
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
            if let Some(model) = self.chosen.get(&conversation.id) {
                conversation.model.clone_from(model);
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

impl App {
    /// The agent of what is open, as talo-core takes it.
    fn agent_id(&self) -> Option<&str> {
        self.chat.as_ref()?.conversation.agent_id.as_deref()
    }

    /// The model of what is open: its messages are sent with it. `None`: the agent's own.
    pub fn model(&self) -> Option<&AgentModelChoice> {
        match (&self.chat, self.draft()) {
            (Some(chat), _) => chat.conversation.model.as_ref(),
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

    /// The levels of effort of the model `id`.
    fn levels(&self, id: &str) -> &[String] {
        let model = self.models().iter().find(|model| model.model_id == id);
        model.map_or(&[], |model| &model.variants)
    }

    /// `Claude default`, or the chosen model; `None` if this agent has no control for it.
    pub fn model_label(&self) -> Option<String> {
        let agents = self.core.as_ref()?.agents();
        if !agents.picks_models(self.agent_id()) || (self.chat.is_none() && self.draft.is_none()) {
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
                let models = self
                    .models()
                    .iter()
                    .filter(|model| found(&model.name) || found(&model.model_id))
                    .map(|model| {
                        let pick = Pick::Model(Some(model.model_id.clone()));
                        (model.name.clone(), pick)
                    });
                let default = found(&default).then_some((default, Pick::Model(None)));
                default.into_iter().chain(models).collect()
            }
            Control::Effort => {
                let levels = self.model().map_or(&[][..], |model| self.levels(&model.model_id));
                let level = |level: &String| {
                    let pick = Pick::Effort(Some(level.clone()));
                    (effort_name(level).to_owned(), pick)
                };
                std::iter::once((DEFAULT_EFFORT.to_owned(), Pick::Effort(None)))
                    .chain(levels.iter().map(level))
                    .collect()
            }
        }
    }

    /// The option in use.
    fn current(&self, control: Control) -> Pick {
        let choice = self.model();
        match control {
            Control::Model => Pick::Model(choice.map(|choice| choice.model_id.clone())),
            Control::Effort => Pick::Effort(choice.and_then(|choice| choice.variant.clone())),
        }
    }

    /// Marks the option in use, or the first one.
    fn mark_current(&mut self) {
        let Some(control) = self.open_menu() else {
            return;
        };
        let current = self.current(control);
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
                    Control::Effort => self.effort_label().is_some(),
                };
                if !shown || !self.can_choose() {
                    return Task::none();
                }
                self.choices.menu = Some(Menu {
                    control,
                    query: String::new(),
                    marked: 0,
                });
                self.mark_current();
                for session in self.terminals.values_mut() {
                    session.set_focused(false);
                }
                let load = if self.list().is_none() {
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

    /// Whether the message field and its controls are in use.
    fn can_choose(&self) -> bool {
        self.composer_enabled() && self.screen == Screen::Chat && !self.has_dialog()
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
        let y = (menu.marked as f32 * ITEM - (SEEN - ITEM) / 2.0).max(0.0);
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
        let close = self.close_menu();
        let model = match pick {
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
            Pick::Effort(level) => self.model().map(|choice| AgentModelChoice {
                variant: level,
                ..choice.clone()
            }),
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
            self.choices.chosen.insert(id.clone(), model.clone());
            self.choices.apply(&mut self.sidebar);
            self.choices.unsaved.insert(id);
            self.store_choices()
        } else {
            if let Some(draft) = &mut self.draft {
                draft.model = Some(model.clone());
            }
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

    /// The controls, at the bottom left of the message field.
    pub(crate) fn choices_view(&self) -> Element<'_, Message> {
        let model = self.model_label().map(|label| (Control::Model, label));
        let effort = self.effort_label().map(|label| (Control::Effort, label.to_owned()));
        let controls = model.into_iter().chain(effort);
        row(controls.map(|(control, label)| self.control_view(control, label)))
            .spacing(4)
            .into()
    }

    fn control_view(&self, control: Control, label: String) -> Element<'_, Message> {
        let p = self.palette;
        let content = row![
            text(label).size(12).wrapping(text::Wrapping::None),
            icon(Icon::ChevronDown, 12.0, p.muted_foreground),
        ]
        .spacing(4)
        .align_y(Center);
        let press = Message::Choices(Event::Toggle(control));
        let button = button(content)
            .padding([4, 8])
            .style(styles::ghost(p))
            .on_press_maybe(self.can_choose().then_some(press));
        let menu = self.choices.menu.as_ref();
        let menu = menu.filter(|menu| menu.control == control);
        popover(button, menu.map(|menu| self.menu_view(menu)), |key| {
            Message::Choices(Event::Key(key))
        })
    }

    fn menu_view(&self, menu: &Menu) -> Element<'_, Message> {
        let p = self.palette;
        let current = self.current(menu.control);
        let options = self.options();
        let found = !options.is_empty();
        let options = options.into_iter().enumerate().map(|(index, (label, pick))| {
            let check: Element<'_, Message> = if pick == current {
                icon(Icon::Check, 14.0, p.foreground)
            } else {
                space().width(14).into()
            };
            let label = text(label).size(13).wrapping(text::Wrapping::None);
            button(row![check, label].spacing(8).align_y(Center).height(Fill))
                .width(Fill)
                .height(ITEM)
                .padding([0, 8])
                .style(styles::menu_item(p, index == menu.marked))
                .on_press(Message::Choices(Event::Pick(pick)))
                .into()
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
        let options = scrollable(column(options))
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
        container(content)
            .id("menu")
            .width(260)
            .padding(4)
            .style(styles::menu(p))
            .into()
    }
}

/// Stores every choice, also after one that fails; the first error. A thread that is gone has
/// nothing to store.
async fn store(core: Core, chosen: Vec<(Option<AgentModelChoice>, String)>) -> Result<(), String> {
    let mut stored = Ok(());
    for (model, id) in chosen {
        if let Err(error) = core.choose_model(id, model).await
            && error.kind != "not_found"
        {
            stored = stored.and(Err(error.to_string()));
        }
    }
    stored
}
