//! The side panel: views in tabs at the right of the chat, and the launcher that opens them. Each view is
//! a module that keeps what it has of each tab; this one has the tabs, the bar and the width.
//!
//! What a view gives, as functions of [`App`] with its name:
//!
//! - `<view>_shown(&At)`: its tab was chosen, its thread opened, or its folder may have changed: read
//!   again what is shown. It comes often, so it keeps the place, the folds and what is typed.
//! - `<view>_closed(TabId)`: its tab is gone, with everything it had running.
//! - `<view>_view(&At)`: what is under the bar.
//! - `<view>_title(TabId)`: the text of its tab, if it is not the name of the view.

use std::collections::HashMap;

use iced::widget::{
    Column, button, column, container, mouse_area, responsive, row, rule, scrollable, space,
    stack, text, tooltip,
};
use iced::{Center, Element, Fill, Length, Padding, Task, keyboard, mouse};
use talo_terminal::TerminalSession;

use crate::icons::{Icon, icon};
use crate::split::Widths;
use crate::{App, Message, Screen, TOP_BAR, background, medium, nav_button, styles, truncate};

pub mod browser;
pub mod diff;
pub mod files;
pub mod links;
pub mod pull_request;
pub mod side_chat;
mod terminals;

/// Over the list of views.
pub const OPEN_A_VIEW: &str = "Open a view";

/// Under this width of the window, the panel covers the chat.
pub const COVERS_UNDER: f32 = 980.0;

/// The most it takes of the window, when it is not maximized.
const MOST: f32 = 0.7;

/// The strip over its edge where it is grabbed.
const GRIP: f32 = 7.0;

/// The characters of a tab's text before it is cut.
const TAB_CHARS: usize = 22;

/// A tab, among all those of the process.
pub type TabId = u64;

/// What a tab shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    Browser,
    Terminal,
    Files,
    Diff,
    PullRequest,
    Links,
    SideChat,
}

impl Kind {
    /// In the order of the launcher.
    pub const ALL: [Kind; 7] = [
        Kind::Browser,
        Kind::Terminal,
        Kind::Files,
        Kind::Diff,
        Kind::PullRequest,
        Kind::Links,
        Kind::SideChat,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Kind::Browser => "Browser",
            Kind::Terminal => "Terminal",
            Kind::Files => "Files",
            Kind::Diff => "Diff",
            Kind::PullRequest => "Pull request",
            Kind::Links => "Linked items",
            Kind::SideChat => "Side chat",
        }
    }

    /// The key that opens it in the launcher.
    pub fn letter(self) -> char {
        match self {
            Kind::Browser => 'B',
            Kind::Terminal => 'T',
            Kind::Files => 'F',
            Kind::Diff => 'D',
            Kind::PullRequest => 'P',
            Kind::Links => 'L',
            Kind::SideChat => 'S',
        }
    }

    fn icon(self) -> Icon {
        match self {
            Kind::Browser => Icon::Globe,
            Kind::Terminal => Icon::Shell,
            Kind::Files => Icon::Files,
            Kind::Diff => Icon::Diff,
            Kind::PullRequest => Icon::PullRequest,
            Kind::Links => Icon::Link,
            Kind::SideChat => Icon::SideChat,
        }
    }

    /// A thread may have several; of the rest, opening it again goes to the one there is.
    fn repeats(self) -> bool {
        matches!(self, Kind::Browser | Kind::Terminal)
    }
}

/// Where a tab is: what its view needs to know.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct At {
    pub tab: TabId,
    /// `None`: the new thread, not saved yet.
    pub thread: Option<String>,
    /// The folder of the thread's repository.
    pub folder: Option<String>,
}

#[derive(Debug, Clone)]
pub enum Event {
    /// The button of the bar, or Cmd+Option+B.
    Toggle,
    /// Opens a view, and the panel with it. Of one that is there already it goes to its tab.
    Open(Kind),
    /// Cmd+D: opens the diff, or closes the panel if it is what is shown.
    ToggleDiff,
    /// The `+`: back to the launcher.
    Launcher,
    /// A click on a tab.
    Choose(TabId),
    Close(TabId),
    /// Over the whole chat, or back.
    Maximize,
    /// The mouse was pressed on its edge.
    Grabbed,
    /// The grabbed edge moved to this x of the window.
    Dragged(f32),
    Released,
}

/// What the panel has in a thread.
#[derive(Debug, Default)]
struct Tabs {
    open: bool,
    maximized: bool,
    tabs: Vec<(TabId, Kind)>,
    /// `None`: the launcher.
    chosen: Option<TabId>,
}

impl Tabs {
    fn chosen(&self) -> Option<(TabId, Kind)> {
        self.tabs.iter().copied().find(|(tab, _)| Some(*tab) == self.chosen)
    }
}

#[derive(Default)]
pub(crate) struct SidePanel {
    /// By thread; `None`: the new one.
    tabs: HashMap<Option<String>, Tabs>,
    last: TabId,
    /// Its edge is grabbed; its x once it moved.
    drag: Option<Option<f32>>,
    /// It was opened, closed or maximized in the thread that is shown: only that is seen moving.
    moves: bool,
    /// The side conversation was used after the main one: Esc is for it.
    beside: bool,
    /// The shells of its terminals.
    pub(crate) terminals: HashMap<TabId, TerminalSession>,
    /// Those of the new thread where nothing was typed, with the folder they are in.
    unused: HashMap<TabId, Option<String>>,
    pub(crate) browser: browser::Browsers,
    pub(crate) diff: diff::Diffs,
    pub(crate) files: files::Folders,
    pub(crate) links: links::Links,
    pub(crate) pull_request: pull_request::PullRequests,
    pub(crate) side_chat: side_chat::SideChats,
}

impl SidePanel {
    /// The new thread was saved as `thread`: its tabs go with it.
    pub(crate) fn adopt(&mut self, thread: &str) {
        if let Some(tabs) = self.tabs.remove(&None) {
            self.tabs.insert(Some(thread.to_owned()), tabs);
        }
    }

    pub(crate) fn is_dragged(&self) -> bool {
        self.drag.is_some()
    }

    /// Another thread is shown: its panel is there as it was, without moving.
    pub(crate) fn hold(&mut self) {
        self.moves = false;
        self.drag = None;
    }
}

/// While the panel's edge is grabbed: the mouse's moves and its release, wherever it is.
pub fn drag_event(
    event: iced::Event,
    _status: iced::event::Status,
    _window: iced::window::Id,
) -> Option<Message> {
    match event {
        iced::Event::Mouse(mouse::Event::CursorMoved { position }) => {
            Some(Message::SidePanel(Event::Dragged(position.x)))
        }
        iced::Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
            Some(Message::SidePanel(Event::Released))
        }
        _ => None,
    }
}

/// While the launcher is shown: the keys of its views, unless a field or a terminal took them.
pub fn launcher_key(
    event: iced::Event,
    status: iced::event::Status,
    _window: iced::window::Id,
) -> Option<Message> {
    let iced::Event::Keyboard(keyboard::Event::KeyPressed {
        key,
        physical_key,
        modifiers,
        repeat: false,
        ..
    }) = event
    else {
        return None;
    };
    if status == iced::event::Status::Captured || !(modifiers - keyboard::Modifiers::SHIFT).is_empty()
    {
        return None;
    }
    let letter = key.to_latin(physical_key)?.to_ascii_uppercase();
    let kind = Kind::ALL.into_iter().find(|kind| kind.letter() == letter)?;
    Some(Message::SidePanel(Event::Open(kind)))
}

impl App {
    /// The panel of what is shown; `None`: nothing was opened in it yet.
    fn tabs(&self) -> Option<&Tabs> {
        self.side.tabs.get(&self.selected().map(str::to_owned))
    }

    fn tabs_mut(&mut self) -> &mut Tabs {
        let thread = self.selected().map(str::to_owned);
        self.side.tabs.entry(thread).or_default()
    }

    /// Where `tab` of what is shown is.
    fn at(&self, tab: TabId) -> At {
        At {
            tab,
            thread: self.selected().map(str::to_owned),
            folder: self.shown_folder().map(str::to_owned),
        }
    }

    /// The folder of the open thread, or of the repository chosen for the new one.
    pub(crate) fn shown_folder(&self) -> Option<&str> {
        match &self.chat {
            Some(chat) => chat.conversation.repository_path.as_deref(),
            None => Some(self.draft()?.repository.as_ref()?.path.as_str()),
        }
    }

    /// Whether the side panel is shown.
    pub fn side_panel_open(&self) -> bool {
        self.screen == Screen::Chat
            && self.error.is_none()
            && self.core.is_some()
            && self.tabs().is_some_and(|tabs| tabs.open)
    }

    /// The tabs of what is shown, in order, each with its view.
    pub fn side_tabs(&self) -> Vec<(TabId, Kind)> {
        self.tabs().map(|tabs| tabs.tabs.clone()).unwrap_or_default()
    }

    /// The tab that is shown; `None`: the launcher, or nothing.
    pub fn side_tab(&self) -> Option<(TabId, Kind)> {
        self.tabs()?.chosen().filter(|_| self.side_panel_open())
    }

    /// The launcher is shown: its keys open its views ([`launcher_key`]).
    pub fn launcher_shown(&self) -> bool {
        self.side_panel_open() && self.side_tab().is_none() && !self.has_dialog()
    }

    /// Whether `kind` can be opened in what is shown.
    pub fn can_open(&self, kind: Kind) -> bool {
        match kind {
            Kind::Browser | Kind::Terminal => true,
            Kind::Files | Kind::Diff => self.shown_folder().is_some(),
            Kind::PullRequest => self.chat.is_some() && self.shown_folder().is_some(),
            Kind::Links => self.chat.is_some(),
            Kind::SideChat => self.can_open_side_chat(),
        }
    }

    /// The room for the chat and the panel.
    fn main_width(&self) -> f32 {
        let sidebar = self.sidebar_width().map_or(0.0, |width| width + 1.0);
        (self.window_size.width - sidebar).max(0.0)
    }

    /// `width` between the least and the most it can have.
    fn panel_fit(&self, width: f32) -> f32 {
        let least = f32::from(background::PANEL_MIN);
        let most = (self.window_size.width * MOST).min(self.main_width() - least);
        width.min(most).max(least).min(self.main_width()).round()
    }

    /// The width of the panel (0: closed) and what the chat leaves it.
    pub(crate) fn side_widths(&self) -> Widths {
        if !self.side_panel_open() {
            return Widths { panel: 0.0, beside: 0.0 };
        }
        let main = self.main_width();
        let least = f32::from(background::PANEL_MIN);
        // Beside it the chat would have no room.
        let covers = self.window_size.width < COVERS_UNDER || main < 2.0 * least;
        let saved = f32::from(self.chat_background.panel_width);
        let dragged = self.side.drag.flatten().map(|x| self.window_size.width - x);
        let width = self.panel_fit(dragged.unwrap_or(saved));
        let maximized = self.tabs().is_some_and(|tabs| tabs.maximized);
        Widths {
            panel: if covers || maximized { main } else { width },
            beside: if covers { 0.0 } else { width },
        }
    }

    /// The chat is under the panel.
    pub(crate) fn covers_chat(&self) -> bool {
        self.side_panel_open() && self.side_widths().panel >= self.main_width()
    }

    /// Something of the chat was asked for: it is seen, also if the panel has to close.
    pub(crate) fn uncover_chat(&mut self) {
        if self.covers_chat() {
            self.side.moves = true;
            self.tabs_mut().maximized = false;
            if self.covers_chat() {
                self.tabs_mut().open = false;
            }
        }
    }

    /// The window or the sidebar has another width: the panel is at its place at once.
    pub(crate) fn follow_width(&mut self) {
        self.side.moves = false;
    }

    /// The letters open the views of the launcher: no terminal has the keyboard.
    pub fn launcher_has_keys(&self) -> bool {
        self.launcher_shown() && !self.terminal_focused()
    }

    /// Whether the panel is seen moving to its width.
    pub(crate) fn side_moves(&self) -> bool {
        self.side.moves && self.moves() && !self.side.is_dragged()
    }

    pub(crate) fn side_event(&mut self, event: Event) -> Task<Message> {
        match event {
            Event::Toggle if self.side_panel_open() => return self.close_side(),
            Event::Toggle => return self.open_side(),
            Event::ToggleDiff => {
                if matches!(self.side_tab(), Some((_, Kind::Diff))) {
                    return self.close_side();
                }
                return self.side_event(Event::Open(Kind::Diff));
            }
            Event::Open(kind) => {
                if self.screen == Screen::Chat && self.core.is_some() && self.can_open(kind) {
                    return self.open_tab(kind).1;
                }
            }
            Event::Launcher => {
                self.tabs_mut().chosen = None;
                return self.release_keyboard();
            }
            Event::Choose(tab) => {
                self.tabs_mut().chosen = Some(tab);
                return self.enter_tab();
            }
            Event::Close(tab) => return self.close_tab(tab),
            Event::Maximize => {
                let tabs = self.tabs_mut();
                tabs.maximized = !tabs.maximized;
                self.side.moves = true;
            }
            Event::Grabbed => self.side.drag = Some(None),
            Event::Dragged(x) => {
                if let Some(drag) = &mut self.side.drag {
                    *drag = Some(x);
                }
            }
            Event::Released => {
                if let Some(Some(x)) = self.side.drag.take() {
                    let width = self.panel_fit(self.window_size.width - x) as u16;
                    return self.change_background(|preference| preference.panel_width = width);
                }
            }
        }
        Task::none()
    }

    fn open_side(&mut self) -> Task<Message> {
        if self.core.is_none() || self.screen != Screen::Chat {
            return Task::none();
        }
        self.side.moves = true;
        self.tabs_mut().open = true;
        self.enter_tab()
    }

    /// Shows the chosen tab, or the launcher, and takes the keyboard from the message field: the keys are
    /// theirs now.
    fn enter_tab(&mut self) -> Task<Message> {
        let unfocus = self.release_keyboard();
        let show = self.show_tab();
        if let Some(tab) = self.side_tab().map(|(tab, _)| tab) {
            self.focus_terminal(tab);
        }
        if let Some(focus) = self.focus_side_chat() {
            return Task::batch([show, focus]);
        }
        Task::batch([unfocus, show])
    }

    /// Hides the panel; what it has goes on.
    fn close_side(&mut self) -> Task<Message> {
        self.side.moves = true;
        self.tabs_mut().open = false;
        self.release_keyboard()
    }

    /// Opens the panel on a tab of `kind`: a new one, or the one there is.
    pub(crate) fn open_tab(&mut self, kind: Kind) -> (TabId, Task<Message>) {
        let there = self
            .side_tabs()
            .into_iter()
            .find(|(_, there)| *there == kind && !kind.repeats());
        let tab = match there {
            Some((tab, _)) => tab,
            None => {
                self.side.last += 1;
                let tab = self.side.last;
                self.tabs_mut().tabs.push((tab, kind));
                tab
            }
        };
        self.tabs_mut().chosen = Some(tab);
        (tab, self.open_side())
    }

    /// Closes a tab; the one next to it takes its place, or the launcher after the last one.
    fn close_tab(&mut self, tab: TabId) -> Task<Message> {
        let tabs = self.tabs_mut();
        let Some(place) = tabs.tabs.iter().position(|(there, _)| *there == tab) else {
            return Task::none();
        };
        let (_, kind) = tabs.tabs.remove(place);
        let chosen = tabs.chosen == Some(tab);
        if chosen {
            let next = tabs.tabs.get(place).or(tabs.tabs.last());
            tabs.chosen = next.map(|(tab, _)| *tab);
        }
        self.tab_closed(tab, kind);
        if chosen {
            return self.enter_tab();
        }
        Task::none()
    }

    /// Drops the panel of a deleted thread and all it had.
    pub(crate) fn forget_side(&mut self, thread: &str) {
        if let Some(tabs) = self.side.tabs.remove(&Some(thread.to_owned())) {
            for (tab, kind) in tabs.tabs {
                self.tab_closed(tab, kind);
            }
        }
    }

    fn tab_closed(&mut self, tab: TabId, kind: Kind) {
        match kind {
            Kind::Browser => self.browser_closed(tab),
            Kind::Terminal => self.terminal_closed(tab),
            Kind::Files => self.files_closed(tab),
            Kind::Diff => self.diff_closed(tab),
            Kind::PullRequest => self.pull_request_closed(tab),
            Kind::Links => self.links_closed(tab),
            Kind::SideChat => self.side_chat_closed(tab),
        }
    }

    /// Tells the chosen view that it is seen, or that what it shows may have changed.
    pub(crate) fn show_tab(&mut self) -> Task<Message> {
        let Some((tab, kind)) = self.side_tab() else {
            return Task::none();
        };
        let at = self.at(tab);
        match kind {
            Kind::Browser => self.browser_shown(&at),
            Kind::Terminal => self.terminal_shown(&at),
            Kind::Files => self.files_shown(&at),
            Kind::Diff => self.diff_shown(&at),
            Kind::PullRequest => self.pull_request_shown(&at),
            Kind::Links => self.links_shown(&at),
            Kind::SideChat => self.side_chat_shown(&at),
        }
    }

    /// The buttons of the bottom panel and of this one, on the thread's bar, or on the panel's while it
    /// is open.
    pub(crate) fn panel_buttons(&self) -> Element<'_, Message> {
        let open = self.side_panel_open();
        let terminal = self.bar_button(
            "terminal-toggle",
            Icon::PanelBottom,
            "Terminal (⌘J)",
            self.chat.is_some() && self.terminal_visible,
            self.chat.is_some().then_some(Message::ToggleTerminal),
        );
        let side = self.bar_button(
            "side-panel-toggle",
            Icon::PanelRight,
            "Side panel (⌥⌘B)",
            open,
            Some(Message::SidePanel(Event::Toggle)),
        );
        row![terminal, side].spacing(4).into()
    }

    /// A button of a bar: 32 pt square, with its name in the tooltip.
    pub(crate) fn bar_button(
        &self,
        id: &'static str,
        kind: Icon,
        name: &'static str,
        active: bool,
        on_press: Option<Message>,
    ) -> Element<'_, Message> {
        let p = self.palette;
        let surface = styles::Surface { color: p.background, alpha: 1.0 };
        let button = container(nav_button(p, surface, kind, None, active, on_press)).id(id);
        let name = container(text(name).size(12)).padding([4, 8]).style(styles::menu(p));
        tooltip(button, name, tooltip::Position::Bottom).gap(6).into()
    }

    /// The panel: its bar, then the chosen view or the launcher.
    pub(crate) fn side_view(&self) -> Element<'_, Message> {
        let p = self.palette;
        let Some(tabs) = self.tabs() else {
            return space().into();
        };
        let view = match tabs.chosen() {
            None => self.launcher_view(),
            Some((tab, kind)) => {
                let at = self.at(tab);
                match kind {
                    Kind::Browser => self.browser_view(&at),
                    Kind::Terminal => self.terminal_tab_view(&at),
                    Kind::Files => self.files_view(&at),
                    Kind::Diff => self.diff_view(&at),
                    Kind::PullRequest => self.pull_request_view(&at),
                    Kind::Links => self.links_view(&at),
                    Kind::SideChat => self.side_chat_view(&at),
                }
            }
        };
        let line = || rule::vertical(1).style(styles::divider(styles::over(p.background, p.border)));
        let panel = column![self.side_bar(tabs), container(view).width(Fill).height(Fill)];
        let panel = container(row![line(), panel]).id("side-panel").style(styles::pane(p));
        // Over the whole chat it has no width of its own to change.
        let grip = (!self.covers_chat()).then(|| {
            mouse_area(space().width(GRIP).height(Fill))
                .interaction(mouse::Interaction::ResizingHorizontally)
                .on_press(Message::SidePanel(Event::Grabbed))
                // As the sidebar's.
                .on_release(Message::SidePanel(Event::Released))
                .into()
        });
        stack([panel.into()].into_iter().chain(grip)).into()
    }

    fn side_bar<'a>(&'a self, tabs: &'a Tabs) -> Element<'a, Message> {
        let p = self.palette;
        // The `+` is after the last tab; the tabs scroll in the room it leaves.
        let start = responsive(move |size| {
            let chips = tabs.tabs.iter().map(|(tab, kind)| self.tab_view(tabs, *tab, *kind));
            let chips = scrollable(row(chips).spacing(4))
                .direction(scrollable::Direction::Horizontal(
                    scrollable::Scrollbar::hidden(),
                ));
            let plus = self.bar_button(
                "side-panel-launcher",
                Icon::Plus,
                OPEN_A_VIEW,
                false,
                tabs.chosen.is_some().then_some(Message::SidePanel(Event::Launcher)),
            );
            let chips = container(chips).max_width((size.width - 36.0).max(0.0));
            row![chips, plus].spacing(4).height(Fill).align_y(Center).into()
        });
        let (kind, name) = if tabs.maximized {
            (Icon::Minimize, "Restore")
        } else {
            (Icon::Maximize, "Maximize")
        };
        let maximize = self.bar_button(
            "side-panel-maximize",
            kind,
            name,
            false,
            Some(Message::SidePanel(Event::Maximize)),
        );
        let bar = row![start, maximize, self.panel_buttons()].spacing(4).align_y(Center);
        // It covers the window's buttons when it takes the whole window.
        let under = self.sidebar_width().is_none()
            && self.side_widths().panel >= self.window_size.width;
        let left = if under { crate::WINDOW_BUTTONS } else { 12.0 };
        mouse_area(
            container(bar)
                .style(styles::tinted(p.foreground))
                .height(TOP_BAR)
                .align_y(Center)
                .padding(Padding { left, ..Padding::from([0, 12]) }),
        )
        .on_press(Message::DragWindow)
        .on_double_click(Message::ZoomWindow)
        .into()
    }

    fn tab_view(&self, tabs: &Tabs, tab: TabId, kind: Kind) -> Element<'_, Message> {
        let p = self.palette;
        let title = match kind {
            Kind::Browser => self.browser_title(tab),
            Kind::Terminal => None,
            Kind::Files => self.files_title(tab),
            Kind::Diff => self.diff_title(tab),
            Kind::PullRequest => self.pull_request_title(tab),
            Kind::Links => self.links_title(tab),
            Kind::SideChat => self.side_chat_title(tab),
        };
        let title = title.unwrap_or_else(|| kind.label().to_owned());
        let active = tabs.chosen == Some(tab);
        let color = if active { p.foreground } else { p.muted_foreground };
        let close = button(icon(Icon::Close, 12.0, p.muted_foreground))
            .padding(3)
            .style(styles::ghost(p))
            .on_press(Message::SidePanel(Event::Close(tab)));
        let title = text(truncate(&title, TAB_CHARS)).size(12).wrapping(text::Wrapping::None);
        let mark = match self.side_file(tab) {
            Some(file) => crate::file_icons::file_icon(files::name_of(file.path), 13.0, p),
            None => icon(kind.icon(), 13.0, color),
        };
        let unsaved = self.side_file(tab).is_some_and(|file| file.unsaved);
        let dot = unsaved.then(|| {
            let round = move |_: &iced::Theme| container::Style {
                background: Some(p.foreground.into()),
                border: iced::border::rounded(3),
                ..container::Style::default()
            };
            container(space()).width(6).height(6).style(round)
        });
        let chip = row![mark, title, dot, close].spacing(6).align_y(Center);
        let surface = styles::Surface { color: p.background, alpha: 1.0 };
        button(chip)
            .padding(Padding { left: 10.0, ..Padding::from([4, 5]) })
            .style(styles::list_item(p, surface, active))
            .on_press(Message::SidePanel(Event::Choose(tab)))
            .into()
    }

    /// `Open a view`, and each view with its key.
    fn launcher_view(&self) -> Element<'_, Message> {
        let p = self.palette;
        let title = container(text(OPEN_A_VIEW).size(14).font(medium()))
            .center_x(Fill)
            .padding(Padding::ZERO.bottom(10));
        let lines = Kind::ALL.into_iter().map(|kind| self.launcher_line(kind));
        let list = column![title, Column::with_children(lines)].width(Length::Fixed(300.0));
        container(list).id("launcher").center(Fill).padding(12).style(styles::tinted(p.foreground)).into()
    }

    fn launcher_line(&self, kind: Kind) -> Element<'_, Message> {
        let p = self.palette;
        let can = self.can_open(kind);
        let dim = styles::mix(p.background, p.muted_foreground, 0.6);
        let color = if can { p.foreground } else { dim };
        let key = container(text(String::from(kind.letter())).size(11).color(if can {
            p.muted_foreground
        } else {
            dim
        }))
        .center(20)
        .style(styles::keys(p));
        let extra = match kind {
            Kind::Browser => self.browser_choices(),
            _ => None,
        };
        let line = row![
            icon(kind.icon(), 15.0, color),
            text(kind.label()).size(14).color(color),
            space::horizontal(),
            extra,
            key
        ]
        .spacing(11)
        .align_y(Center);
        let surface = styles::Surface { color: p.background, alpha: 1.0 };
        button(line)
            .width(Fill)
            .padding([7, 8])
            .style(styles::list_item(p, surface, false))
            .on_press_maybe(can.then_some(Message::SidePanel(Event::Open(kind))))
            .into()
    }
}
