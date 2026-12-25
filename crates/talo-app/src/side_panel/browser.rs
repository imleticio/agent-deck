//! The browser of the side panel: a web page per tab, with its address over it. The page itself is a view
//! of the system ([`crate::web_view`]); here is what it was asked for, what it says of itself, and whether
//! it can be seen.

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use iced::advanced::widget::{Tree, tree};
use iced::advanced::{Clipboard, Layout, Shell, Widget, layout, renderer};
use iced::widget::{
    Column, button, column, container, operation, row, rule, sensor, space, stack, text, text_input, tooltip,
};
use iced::{
    Center, Color, Element, Fill, Length, Padding, Rectangle, Renderer, Size, Task, Theme, keyboard, mouse,
    window,
};
use talo_core::local_servers::{LocalServer, local_servers};

use super::{At, Kind, TabId};
use crate::field_keys::field_keys;
use crate::icons::{Icon, icon};
use crate::popover::{Key, popover};
use crate::web_view::{self, Order, Place, Report, Shortcut, State, is_allowed};
use crate::{App, Message, medium, motion, reading, styles, truncate};

/// In the address field while it is empty.
pub const PLACEHOLDER: &str = "Search or enter an address";
/// Over the servers of this computer.
pub const LOCAL_SERVERS: &str = "Local servers";
pub const NO_SERVERS: &str = "No local servers";
pub const RETRY: &str = "Retry";
/// The button that opens the page in the browser of the system.
pub const EXTERNAL: &str = "Open in the default browser";
const LOOKING: &str = "Looking for local servers…";
const ONLY_WEB: &str = "Only http and https addresses open here";

/// The id of the address field.
pub const ADDRESS: &str = "browser-address";
/// The id of the place of the page.
pub const PAGE: &str = "browser-page";
/// The id of the chevron of the launcher.
pub const CHOICES: &str = "browser-choices";

/// The servers are looked for this long before the panel says so.
const SLOW: Duration = Duration::from_millis(300);

/// The height of the line of the progress, under the address.
const LINE: f32 = 2.0;
/// The most of an address and of a title that a page gives: they are drawn whole.
const LONGEST_URL: usize = 8_192;
const LONGEST_TITLE: usize = 300;

#[derive(Debug, Clone)]
pub enum Event {
    Typed(TabId, String),
    /// Enter in the address field.
    Go(TabId),
    Back(TabId),
    Forward(TabId),
    Reload(TabId),
    Stop(TabId),
    /// Opens the page in the browser of the system.
    External(TabId),
    /// It could not be opened there.
    NotOpened(String),
    /// A server of this computer, in an empty tab.
    Server(TabId, u16),
    /// The address field is there: that of a new tab has the keyboard.
    Shown(TabId),
    /// Where the page is on the window, and whether it stays there.
    Placed { tab: TabId, bounds: Rectangle, still: bool },
    /// The page of `tab` says something, after `request`.
    Told { tab: TabId, request: u64, report: Report },
    Shortcut(Shortcut),
    /// The chevron of the launcher.
    Choices,
    /// With its menu open.
    Key(Key),
    /// A server of the menu.
    Choose(u16),
    /// The servers were read, or why not.
    Servers { request: u64, servers: Result<Vec<LocalServer>, String> },
    /// They are still being read.
    ServersSlow(u64),
    ReadServers,
}

/// Why there is no page.
#[derive(Debug, Clone, PartialEq)]
pub struct Failure {
    pub reason: String,
    /// `None`: an address that cannot be asked for again.
    pub url: Option<String>,
    at: Instant,
}

/// The browser of a tab.
#[derive(Debug, Default)]
pub struct Browser {
    /// Its address was not on screen yet.
    new: bool,
    /// What is written in the address and was not asked for.
    typed: Option<String>,
    /// The address asked for, until its page comes.
    wanted: Option<String>,
    /// The page there is, as it last said.
    state: State,
    /// There is a page to see.
    committed: bool,
    failure: Option<Failure>,
    /// Counts what was asked for: what comes from before is late.
    request: u64,
    /// Where its page goes, and whether that has stopped moving.
    placed: Option<(Rectangle, bool)>,
}

impl Browser {
    /// The address of what is asked for, of what failed or of the page.
    pub fn url(&self) -> Option<&str> {
        let failed = self.failure.as_ref().and_then(|failure| failure.url.as_deref());
        self.wanted.as_deref().or(failed).or(self.state.url.as_deref())
    }

    /// What the address field has.
    pub fn address(&self) -> &str {
        self.typed.as_deref().or(self.url()).unwrap_or_default()
    }

    pub fn is_loading(&self) -> bool {
        self.state.loading
    }

    /// Why there is no page to see.
    pub fn failure(&self) -> Option<&Failure> {
        self.failure.as_ref()
    }

    pub fn request(&self) -> u64 {
        self.request
    }

    /// Whether there was nothing to go to yet.
    pub fn is_blank(&self) -> bool {
        self.url().is_none() && self.failure.is_none()
    }

    pub fn goes_back(&self) -> bool {
        // To the page that is behind the error.
        self.state.back || self.failure.is_some() && self.committed
    }

    pub fn goes_forward(&self) -> bool {
        self.state.forward && self.failure.is_none()
    }

    /// The name of the page, or of its server; `None` without a page.
    fn title(&self) -> Option<String> {
        let title = self.state.title.trim();
        let named = self.failure.is_none() && self.wanted.is_none() && !title.is_empty();
        if named { Some(title.to_owned()) } else { host(self.url()?) }
    }

    fn ask(&mut self) -> u64 {
        self.request += 1;
        self.request
    }

    fn load(&mut self, tab: TabId, url: String) -> Order {
        self.typed = None;
        self.wanted = Some(url.clone());
        self.state.loading = true;
        self.state.progress = 0.0;
        Order::Load { tab, request: self.ask(), url }
    }

    /// Stops what is on its way, if anything is.
    fn give_up(&mut self, tab: TabId) -> Option<Order> {
        self.wanted.take()?;
        self.state.loading = false;
        Some(Order::Stop { tab, request: self.ask() })
    }

    fn told(&mut self, report: Report) {
        match report {
            Report::State(mut state) => {
                state.url = state.url.map(|url| cut(url, LONGEST_URL));
                state.title = cut(state.title, LONGEST_TITLE);
                // To a part of the same page: nothing else says that it is there.
                if self.committed && !state.loading && self.wanted == state.url {
                    self.wanted = None;
                }
                self.state = state;
            }
            Report::Committed => {
                self.committed = true;
                self.failure = None;
                self.wanted = None;
            }
            Report::Ended(reason) => {
                let Some(url) = self.wanted.take() else {
                    return;
                };
                self.state.loading = false;
                self.failure =
                    reason.map(|reason| Failure { reason, url: Some(url), at: Instant::now() });
            }
            Report::Failed { url, reason, gone } => {
                self.committed &= !gone;
                let url = url.or(self.wanted.take()).or(self.state.url.clone());
                // Tried again, what fails for the same reason is there already.
                let at = self.failure.as_ref().filter(|last| last.reason == reason);
                let at = at.map_or_else(Instant::now, |last| last.at);
                self.wanted = None;
                self.state.loading = false;
                self.failure = Some(Failure { reason, url, at });
            }
            Report::Keyboard(true) => self.typed = None,
            Report::Keyboard(false) | Report::Shortcut(_) => {}
        }
    }
}

fn cut(mut text: String, longest: usize) -> String {
    text.truncate(text.floor_char_boundary(longest));
    text
}

/// The servers of this computer, as last read.
#[derive(Debug, Default)]
struct Servers {
    /// `None`: not read yet. The old ones stay until the new ones come.
    read: Option<Result<Vec<LocalServer>, String>>,
    reading: bool,
    slow: bool,
    request: u64,
}

/// The menu of the launcher.
#[derive(Debug)]
struct Choices {
    /// The server that Enter opens.
    marked: usize,
    opened: Instant,
}

#[derive(Debug, Default)]
pub(crate) struct Browsers {
    tabs: HashMap<TabId, Browser>,
    servers: Servers,
    choices: Option<Choices>,
    /// What the pages were last told to show.
    shown: Option<Place>,
    /// The tab whose page has the keyboard.
    typing: Option<TabId>,
    /// Not sent yet.
    orders: Vec<Order>,
    /// Sent to the window, which carries them out in this order.
    sent: Arc<Mutex<Vec<Order>>>,
}

/// The address of what is written in the field: `localhost`, an address of this network or only a port go
/// to http, a name with a dot to https, and the rest is searched for. `None`: nothing is written.
pub fn address(typed: &str) -> Option<Result<String, String>> {
    let typed = typed.trim();
    if typed.is_empty() {
        return None;
    }
    if typed.eq_ignore_ascii_case("about:blank") {
        return Some(Ok("about:blank".into()));
    }
    // What a page can do harm with, or belongs to another app.
    let others =
        ["javascript", "data", "file", "blob", "about", "view-source", "vbscript", "mailto", "tel", "sms"];
    let scheme = typed.split(':').next().unwrap_or_default();
    let other = typed.contains(':') && others.iter().any(|other| scheme.eq_ignore_ascii_case(other));
    if let Some((scheme, _)) = typed.split_once("://")
        // Not one that goes later in the address.
        && scheme.chars().all(|it| it.is_ascii_alphanumeric() || matches!(it, '+' | '-' | '.'))
    {
        return Some(match url::Url::parse(typed) {
            Ok(url) if is_allowed(url.as_str()) => Ok(url.into()),
            Err(error) if is_allowed(typed) => Err(format!("This address is not valid: {error}")),
            _ => Err(ONLY_WEB.into()),
        });
    }
    if other {
        return Some(Err(ONLY_WEB.into()));
    }
    if let Ok(port @ 1..) = typed.strip_prefix(':').unwrap_or(typed).parse::<u16>() {
        return Some(Ok(local(port)));
    }
    Some(Ok(web(typed).unwrap_or_else(|| searched(typed))))
}

/// The address of `typed` without its scheme, if it looks like one.
fn web(typed: &str) -> Option<String> {
    let name = typed.split(['/', '?', '#']).next()?;
    if typed.contains(char::is_whitespace) || name.contains('@') {
        return None;
    }
    let (host, port) = match name.rsplit_once(':') {
        // An IPv6 one has more of them.
        Some((host, port)) if !port.ends_with(']') => (host, Some(port.parse::<u16>().ok()?)),
        _ => (name, None),
    };
    let ip = host.trim_matches(['[', ']']).parse::<IpAddr>().is_ok();
    let lower = host.to_ascii_lowercase();
    let near = ip || lower == "localhost" || lower.ends_with(".localhost") || lower.ends_with(".local");
    let dotted = host.contains('.') && !host.starts_with('.') && !host.ends_with('.');
    if !near && !dotted && port.is_none() {
        return None;
    }
    let scheme = if dotted && !near { "https" } else { "http" };
    let url = url::Url::parse(&format!("{scheme}://{typed}")).ok()?;
    Some(url.into())
}

fn searched(words: &str) -> String {
    let query = [("q", words)];
    let search = url::Url::parse_with_params("https://duckduckgo.com/", &query);
    search.map_or_else(|_| "https://duckduckgo.com/".into(), Into::into)
}

/// The address of a server of this computer.
fn local(port: u16) -> String {
    format!("http://localhost:{port}/")
}

/// The server of `url`, with its port if it is not the usual one.
pub(crate) fn host(url: &str) -> Option<String> {
    let url = url::Url::parse(url).ok()?;
    let host = url.host_str()?;
    Some(url.port().map_or_else(|| host.to_owned(), |port| format!("{host}:{port}")))
}

/// While a browser is shown: its shortcuts, when its page does not have the keyboard.
pub fn browser_key(event: iced::Event, _status: iced::event::Status, _window: window::Id) -> Option<Message> {
    let iced::Event::Keyboard(keyboard::Event::KeyPressed {
        key, physical_key, modifiers, repeat: false, ..
    }) = event
    else {
        return None;
    };
    let shortcut = Shortcut::of(key.to_latin(physical_key)?)?;
    (modifiers == keyboard::Modifiers::COMMAND).then_some(Message::Browser(Event::Shortcut(shortcut)))
}

impl App {
    /// The browser of a tab of the panel, once it was shown.
    pub fn browser(&self, tab: TabId) -> Option<&Browser> {
        self.side.browser.tabs.get(&tab)
    }

    /// The tab whose browser is shown.
    pub fn shown_browser(&self) -> Option<TabId> {
        self.side_tab().filter(|(_, kind)| *kind == Kind::Browser).map(|(tab, _)| tab)
    }

    /// The page that is seen, and where on the window. None is while it moves, there is an error in its place
    /// or something of the app goes over it: it would be under the page.
    pub fn shown_page(&self) -> Option<(TabId, Rectangle)> {
        self.page_place().filter(|place| place.seen).map(|place| (place.tab, place.bounds))
    }

    fn page_place(&self) -> Option<Place> {
        let tab = self.shown_browser()?;
        let browser = self.browser(tab)?;
        let (bounds, still) = browser.placed?;
        let seen = still && browser.committed && browser.failure.is_none() && !self.covers_pages();
        let widths = self.side_widths();
        Some(Place { tab, bounds, stretches: widths.panel != widths.beside, seen })
    }

    /// Whether something of the app that may go over the side panel is open. Add here what else does.
    fn covers_pages(&self) -> bool {
        self.has_dialog()
            || self.choices.is_open()
            || self.projects.is_open()
    }

    /// Tells the pages what changed for them after a message.
    pub(crate) fn follow_pages(&mut self) -> Option<Task<Message>> {
        if self.side.browser.choices.is_some() && !self.launcher_shown() {
            self.side.browser.choices = None;
        }
        let shown = self.shown_browser();
        for (tab, browser) in &mut self.side.browser.tabs {
            if Some(*tab) != shown {
                // Back here, its place may be another.
                browser.placed = None;
            }
        }
        let place = self.page_place();
        // A terminal took the keyboard without a click, as with Cmd+J.
        let taken = self.side.browser.typing.is_some()
            && self.sessions_mut().any(|session| session.is_focused());
        let browsers = &mut self.side.browser;
        if place != browsers.shown {
            browsers.shown = place;
            browsers.orders.push(Order::Show(place));
        }
        if taken {
            browsers.typing = None;
            browsers.orders.push(Order::TakeKeyboard);
        }
        let orders = std::mem::take(&mut browsers.orders);
        if orders.is_empty() {
            return None;
        }
        let window = self.window_id?;
        browsers.sent.lock().unwrap_or_else(PoisonError::into_inner).extend(orders);
        // The tasks may get there in another order, so the first one takes all there is.
        let sent = browsers.sent.clone();
        let run = window::run(window, move |window| web_view::obey(window, take(&sent)));
        Some(run.discard())
    }

    /// Takes what the pages were told and no window carried out: without one, all of it.
    pub fn take_page_orders(&self) -> Vec<Order> {
        take(&self.side.browser.sent)
    }

    /// Opens `url` in a new tab of the browser.
    pub(crate) fn open_in_browser(&mut self, url: String) -> Task<Message> {
        let (tab, open) = self.open_tab(Kind::Browser);
        self.load(tab, url);
        open
    }

    fn load(&mut self, tab: TabId, url: String) {
        let browsers = &mut self.side.browser;
        if let Some(browser) = browsers.tabs.get_mut(&tab) {
            browsers.orders.push(browser.load(tab, url));
        }
    }

    pub(crate) fn browser_event(&mut self, event: Event) -> Task<Message> {
        match event {
            Event::Typed(tab, typed) => {
                if let Some(browser) = self.side.browser.tabs.get_mut(&tab) {
                    browser.typed = Some(typed);
                }
            }
            Event::Go(tab) => return self.go(tab),
            Event::Back(tab) => self.go_back(tab),
            Event::Forward(tab) => {
                let browsers = &mut self.side.browser;
                if let Some(browser) = browsers.tabs.get_mut(&tab).filter(|it| it.goes_forward()) {
                    browser.typed = None;
                    browsers.orders.push(Order::Forward { tab, request: browser.ask() });
                }
            }
            Event::Reload(tab) => self.reload(tab),
            Event::Stop(tab) => {
                let browsers = &mut self.side.browser;
                if let Some(browser) = browsers.tabs.get_mut(&tab) {
                    browser.state.loading = false;
                    // It was not there yet: it stays written, to go again.
                    if let Some(wanted) = browser.wanted.take() {
                        browser.typed.get_or_insert(wanted);
                    }
                    // What it said of that is late.
                    browsers.orders.push(Order::Stop { tab, request: browser.ask() });
                }
            }
            Event::External(tab) => {
                let url = self.browser(tab).and_then(Browser::url).map(str::to_owned);
                if let Some(url) = url.filter(|url| is_allowed(url)) {
                    return self.open_outside(url);
                }
            }
            Event::NotOpened(error) => self.notice = Some(error),
            Event::Server(tab, port) => {
                self.load(tab, local(port));
                return self.release_keyboard();
            }
            Event::Shown(tab) => {
                let browser = self.side.browser.tabs.get_mut(&tab);
                let new = browser.is_some_and(|browser| std::mem::take(&mut browser.new) && browser.is_blank());
                if new && self.shown_browser() == Some(tab) && !self.has_dialog() {
                    return self.enter_address();
                }
            }
            Event::Placed { tab, bounds, still } => {
                if let Some(browser) = self.side.browser.tabs.get_mut(&tab) {
                    browser.placed = Some((bounds, still));
                }
            }
            Event::Told { tab, request, report } => return self.page_told(tab, request, report),
            Event::Shortcut(shortcut) => {
                if let Some(tab) = self.shown_browser().filter(|_| !self.has_dialog()) {
                    match shortcut {
                        Shortcut::Address => return self.enter_address(),
                        Shortcut::Reload => self.reload(tab),
                        Shortcut::Back => self.go_back(tab),
                        Shortcut::Forward => return self.browser_event(Event::Forward(tab)),
                    }
                }
            }
            Event::Choices => {
                if self.side.browser.choices.take().is_none() && self.launcher_shown() {
                    self.side.browser.choices = Some(Choices { marked: 0, opened: Instant::now() });
                    return self.read_servers();
                }
            }
            Event::Key(key) => return self.choices_key(key),
            Event::Choose(port) => {
                self.side.browser.choices = None;
                return self.open_in_browser(local(port));
            }
            Event::Servers { request, servers } => {
                let there = &mut self.side.browser.servers;
                if request == there.request {
                    *there = Servers { read: Some(servers), request, ..Servers::default() };
                    let last = self.servers().len().saturating_sub(1);
                    if let Some(choices) = &mut self.side.browser.choices {
                        choices.marked = choices.marked.min(last);
                    }
                }
            }
            Event::ServersSlow(request) => {
                let servers = &mut self.side.browser.servers;
                servers.slow |= servers.reading && request == servers.request;
            }
            Event::ReadServers => return self.read_servers(),
        }
        Task::none()
    }

    /// Goes to what is written in the address.
    fn go(&mut self, tab: TabId) -> Task<Message> {
        let Some(browser) = self.side.browser.tabs.get_mut(&tab) else {
            return Task::none();
        };
        match address(browser.address()) {
            None => return Task::none(),
            Some(Ok(url)) => self.load(tab, url),
            Some(Err(reason)) => {
                let failure = Failure { reason, url: None, at: Instant::now() };
                browser.failure = Some(failure);
                // What was on its way would take its place.
                let stop = browser.give_up(tab);
                self.side.browser.orders.extend(stop);
            }
        }
        self.release_keyboard()
    }

    fn go_back(&mut self, tab: TabId) {
        let browsers = &mut self.side.browser;
        let Some(browser) = browsers.tabs.get_mut(&tab).filter(|it| it.goes_back()) else {
            return;
        };
        browser.typed = None;
        if browser.failure.take().is_some() && browser.committed {
            let stop = browser.give_up(tab);
            return browsers.orders.extend(stop);
        }
        browsers.orders.push(Order::Back { tab, request: browser.ask() });
    }

    /// Asks for the page again, or for the one that failed.
    fn reload(&mut self, tab: TabId) {
        let Some(browser) = self.side.browser.tabs.get_mut(&tab) else {
            return;
        };
        if browser.failure.is_some() || !browser.committed {
            if let Some(url) = browser.url().map(str::to_owned) {
                self.load(tab, url);
            }
            return;
        }
        browser.typed = None;
        let request = browser.ask();
        self.side.browser.orders.push(Order::Reload { tab, request });
    }

    /// Gives the keyboard to the address, with all of it selected.
    fn enter_address(&mut self) -> Task<Message> {
        self.side.browser.typing = None;
        self.side.browser.orders.push(Order::TakeKeyboard);
        let _ = self.release_keyboard();
        // Focusing it takes the focus from the rest.
        operation::focus(ADDRESS).chain(operation::select_all(ADDRESS))
    }

    fn page_told(&mut self, tab: TabId, request: u64, report: Report) -> Task<Message> {
        let browsers = &mut self.side.browser;
        // The tab was closed, or something else was asked for since.
        let Some(browser) = browsers.tabs.get_mut(&tab).filter(|it| request >= it.request) else {
            return Task::none();
        };
        let keyboard = match &report {
            Report::Keyboard(has) => Some(*has),
            Report::Shortcut(shortcut) => return self.browser_event(Event::Shortcut(*shortcut)),
            _ => None,
        };
        browser.told(report);
        match keyboard {
            Some(true) => {
                browsers.typing = Some(tab);
                // The fields and the terminals would go on as if the keys were theirs.
                return self.release_keyboard();
            }
            Some(false) if browsers.typing == Some(tab) => browsers.typing = None,
            _ => {}
        }
        Task::none()
    }

    fn open_outside(&self, url: String) -> Task<Message> {
        let opener = self.reading.link_opener.clone();
        Task::perform(crate::off_thread(move || reading::open(opener, &url)), |result| {
            result.unwrap_or_else(|| Err("the opener stopped".into()))
        })
        .then(|result| match result {
            Ok(()) => Task::none(),
            Err(error) => {
                let error = format!("Could not open the page: {error}");
                Task::done(Message::Browser(Event::NotOpened(error)))
            }
        })
    }

    /// Reads the servers of this computer, unless they are being read.
    fn read_servers(&mut self) -> Task<Message> {
        let servers = &mut self.side.browser.servers;
        if servers.reading {
            return Task::none();
        }
        servers.request += 1;
        servers.reading = true;
        let request = servers.request;
        let read = Task::perform(local_servers(), move |servers| {
            let servers = servers.map_err(|error| error.to_string());
            Message::Browser(Event::Servers { request, servers })
        });
        let slow = Task::perform(talo_core::worktrees::pause(SLOW), move |()| {
            Message::Browser(Event::ServersSlow(request))
        });
        Task::batch([read, slow])
    }

    fn servers(&self) -> &[LocalServer] {
        match &self.side.browser.servers.read {
            Some(Ok(servers)) => servers,
            _ => &[],
        }
    }

    fn choices_key(&mut self, key: Key) -> Task<Message> {
        let last = self.servers().len().saturating_sub(1);
        let Some(choices) = &mut self.side.browser.choices else {
            return Task::none();
        };
        let marked = choices.marked;
        match key {
            Key::Up => choices.marked = marked.saturating_sub(1),
            Key::Down => choices.marked = (marked + 1).min(last),
            Key::Escape => self.side.browser.choices = None,
            Key::Enter => {
                if let Some(port) = self.servers().get(marked).map(|server| server.port) {
                    return self.browser_event(Event::Choose(port));
                }
            }
            Key::Left | Key::Right | Key::Digit(_) => {}
        }
        Task::none()
    }

    pub(super) fn browser_shown(&mut self, at: &At) -> Task<Message> {
        let tab = at.tab;
        let browser = self.side.browser.tabs.entry(tab);
        let browser = browser.or_insert_with(|| Browser { new: true, ..Browser::default() });
        if browser.is_blank() { self.read_servers() } else { Task::none() }
    }

    pub(super) fn browser_closed(&mut self, tab: TabId) {
        let browsers = &mut self.side.browser;
        if browsers.tabs.remove(&tab).is_some() {
            browsers.orders.push(Order::Close(tab));
        }
        if browsers.typing == Some(tab) {
            browsers.typing = None;
        }
    }

    pub(super) fn browser_title(&self, tab: TabId) -> Option<String> {
        self.browser(tab)?.title()
    }

    pub(super) fn browser_view(&self, at: &At) -> Element<'_, Message> {
        let p = self.palette;
        let tab = at.tab;
        let Some(browser) = self.browser(tab) else {
            return space().into();
        };
        let line = rule::horizontal(1).style(styles::divider(styles::over(p.background, p.border)));
        let progress = progress(browser.is_loading(), browser.state.progress, p.primary, self.moves());
        let under = stack![container(line).height(LINE), progress];
        let page: Element<'_, Message> = if let Some(failure) = &browser.failure {
            self.failure_view(tab, browser, failure)
        } else if browser.is_blank() {
            self.blank_view(tab)
        } else {
            // While it is hidden, its place has its color.
            let color = browser.state.background.filter(|_| browser.committed);
            let hole = Hole {
                tab,
                color: color.unwrap_or(p.background),
                known: browser.placed,
                window: self.window_size,
                dragged: self.side.is_dragged(),
            };
            container(Element::new(hole)).id(PAGE).into()
        };
        column![self.address_view(tab, browser), under, page].into()
    }

    /// Back, forward, reload or stop, the address, and the button that opens it out of the app.
    fn address_view<'a>(&'a self, tab: TabId, browser: &'a Browser) -> Element<'a, Message> {
        let p = self.palette;
        let on = |can: bool, event: Event| can.then_some(Message::Browser(event));
        let back = self.tool(
            "browser-back",
            Icon::ArrowLeft,
            "Back (⌘[)",
            on(browser.goes_back(), Event::Back(tab)),
        );
        let forward = self.tool(
            "browser-forward",
            Icon::ArrowRight,
            "Forward (⌘])",
            on(browser.goes_forward(), Event::Forward(tab)),
        );
        let reload = if browser.is_loading() {
            self.tool("browser-stop", Icon::Close, "Stop", on(true, Event::Stop(tab)))
        } else {
            let can = browser.url().is_some();
            self.tool("browser-reload", Icon::Reload, "Reload (⌘R)", on(can, Event::Reload(tab)))
        };
        let field = text_input(PLACEHOLDER, browser.address())
            .id(ADDRESS)
            .size(13)
            .padding([5, 10])
            .style(styles::answer_field(p))
            .on_input(move |typed| Message::Browser(Event::Typed(tab, typed)))
            .on_submit(Message::Browser(Event::Go(tab)));
        // While the panel opens there is no field to give the keyboard to.
        let field = sensor(container(field_keys(field)).padding([0, 4]))
            .key(tab)
            .on_show(move |_| Message::Browser(Event::Shown(tab)));
        let external = self.tool(
            "browser-external",
            Icon::External,
            EXTERNAL,
            on(browser.url().is_some_and(is_allowed), Event::External(tab)),
        );
        row![back, forward, reload, field, external]
            .spacing(2)
            .height(40)
            .padding(Padding { left: 10.0, right: 10.0, ..Padding::ZERO })
            .align_y(Center)
            .into()
    }

    /// A small button of the browser's bar, dimmed when it cannot be pressed. Its name goes over it: under it
    /// is the page.
    fn tool(
        &self,
        id: &'static str,
        kind: Icon,
        name: &'static str,
        on_press: Option<Message>,
    ) -> Element<'_, Message> {
        let p = self.palette;
        let dim = styles::mix(p.background, p.muted_foreground, 0.4);
        let color = if on_press.is_some() { p.muted_foreground } else { dim };
        let surface = styles::Surface { color: p.background, alpha: 1.0 };
        let style = styles::nav_item(p, surface, false);
        let button = button(icon(kind, 14.0, color))
            .padding(7)
            .style(move |theme, status| match status {
                button::Status::Disabled => button::Style { background: None, ..style(theme, status) },
                _ => style(theme, status),
            })
            .on_press_maybe(on_press);
        let name = container(text(name).size(12)).padding([4, 8]).style(styles::menu(p));
        tooltip(container(button).id(id), name, tooltip::Position::Top).gap(6).into()
    }

    /// Why there is no page, in its place.
    fn failure_view<'a>(&'a self, tab: TabId, browser: &Browser, failure: &'a Failure) -> Element<'a, Message> {
        let p = self.palette;
        let url = failure.url.as_ref().map(|url| text(truncate(url, 60)).size(12).color(p.muted_foreground));
        let again = failure.url.is_some().then(|| {
            let press = Message::Browser(Event::Reload(tab));
            button(text(RETRY).size(12))
                .padding([5, 12])
                .style(styles::outline(p))
                .on_press_maybe((!browser.is_loading()).then_some(press))
        });
        let dim = styles::mix(p.background, p.muted_foreground, 0.6);
        let words = column![
            icon(Icon::Globe, 28.0, dim),
            text(&failure.reason).size(14).font(medium()).align_x(Center),
            url,
            again.map(|again| container(again).padding(Padding::ZERO.top(6))),
        ]
        .spacing(10)
        .align_x(Center)
        .max_width(380);
        let words = motion::pop(words, self.moves().then_some(failure.at));
        container(words).id("browser-failure").center(Fill).padding(24).into()
    }

    /// A tab without a page: the servers of this computer.
    fn blank_view(&self, tab: TabId) -> Element<'_, Message> {
        let p = self.palette;
        let servers = &self.side.browser.servers;
        let surface = styles::Surface { color: p.background, alpha: 1.0 };
        let lines = self.servers().iter().map(|server| {
            button(self.server_line(server))
                .width(Fill)
                .padding([7, 8])
                .style(styles::list_item(p, surface, false))
                .on_press(Message::Browser(Event::Server(tab, server.port)))
                .into()
        });
        let title = container(text(LOCAL_SERVERS).size(12).color(p.muted_foreground)).padding([0, 8]);
        let list = column![title, Column::with_children(lines).spacing(1), self.servers_note()].spacing(6);
        // They unfold when they are known, and only then.
        let list = motion::unfold(list, servers.read.is_some() || servers.slow, self.moves());
        let list = container(list).max_width(420).padding(Padding { top: 24.0, ..Padding::from([12, 16]) });
        let list = iced::widget::scrollable(container(list).center_x(Fill)).style(styles::scrollbar(p));
        container(list).id("browser-servers").width(Fill).height(Fill).into()
    }

    /// `localhost:3000`, and its program.
    fn server_line(&self, server: &LocalServer) -> Element<'_, Message> {
        let p = self.palette;
        let program = text(truncate(&server.program, 24)).size(12).color(p.muted_foreground);
        let address = text(format!("localhost:{}", server.port)).size(13).color(p.foreground);
        row![
            icon(Icon::Globe, 14.0, p.muted_foreground),
            address.wrapping(text::Wrapping::None),
            space::horizontal(),
            program.wrapping(text::Wrapping::None),
        ]
        .spacing(10)
        .align_y(Center)
        .into()
    }

    /// What there is to say of the servers besides their list.
    fn servers_note(&self) -> Option<Element<'_, Message>> {
        let p = self.palette;
        let servers = &self.side.browser.servers;
        let note = |words: &str| {
            let words = text(words.to_owned()).size(12).color(p.muted_foreground);
            container(words).padding([6, 8])
        };
        match &servers.read {
            Some(Ok(servers)) if servers.is_empty() => Some(note(NO_SERVERS).into()),
            Some(Ok(_)) => None,
            Some(Err(error)) => {
                let again = button(text(RETRY).size(12))
                    .padding([4, 10])
                    .style(styles::outline(p))
                    .on_press_maybe((!servers.reading).then_some(Message::Browser(Event::ReadServers)));
                Some(row![note(error).width(Fill), again].width(Fill).align_y(Center).into())
            }
            None => servers.slow.then(|| note(LOOKING).into()),
        }
    }

    /// The chevron of `Browser` in the launcher: the servers of this computer, each in a new tab.
    pub(super) fn browser_choices(&self) -> Option<Element<'_, Message>> {
        let p = self.palette;
        let choices = self.side.browser.choices.as_ref();
        let surface = styles::Surface { color: p.background, alpha: 1.0 };
        let chevron = button(icon(Icon::ChevronDown, 12.0, p.muted_foreground))
            .padding(4)
            .style(styles::nav_item(p, surface, choices.is_some()))
            .on_press(Message::Browser(Event::Choices));
        let menu = choices.map(|choices| {
            let lines = self.servers().iter().enumerate().map(|(index, server)| {
                button(self.server_line(server))
                    .width(Fill)
                    .padding([6, 8])
                    .style(styles::menu_item(p, index == choices.marked))
                    .on_press(Message::Browser(Event::Choose(server.port)))
                    .into()
            });
            let title = container(text(LOCAL_SERVERS).size(12).color(p.muted_foreground)).padding([4, 8]);
            let lines = column![title, Column::with_children(lines), self.servers_note()];
            let lines = iced::widget::scrollable(lines).style(styles::scrollbar(p));
            let menu = container(container(lines).max_height(320))
                .id("browser-menu")
                .width(270)
                .padding(4)
                .style(styles::menu(p));
            motion::pop(menu, self.moves().then_some(choices.opened))
        });
        let chevron = container(chevron).id(CHOICES);
        Some(popover(chevron, menu, false, |key| Message::Browser(Event::Key(key))))
    }
}

fn take(sent: &Mutex<Vec<Order>>) -> Vec<Order> {
    std::mem::take(&mut sent.lock().unwrap_or_else(PoisonError::into_inner))
}

/// The place of a page. It says where it is as it changes: also while it moves, when the page is not seen.
struct Hole {
    tab: TabId,
    color: Color,
    /// What it said last.
    known: Option<(Rectangle, bool)>,
    /// The size of the window: its page goes along with it.
    window: Size,
    /// So does it with the edge of the panel.
    dragged: bool,
}

/// Where a [`Hole`] was in the last frame.
#[derive(Default)]
struct Last {
    bounds: Option<Rectangle>,
    window: Size,
    moved: bool,
}

impl Hole {
    /// What to say of being at `bounds` in this frame, and whether to look again in the next one.
    fn follow(&self, last: &mut Last, bounds: Rectangle) -> (Option<(Rectangle, bool)>, bool) {
        let moved = last.bounds != Some(bounds);
        let resized = last.window != self.window;
        // A jump, as with the sidebar, is only one frame long.
        let slides = moved && last.moved && !resized && !self.dragged;
        *last = Last { bounds: Some(bounds), window: self.window, moved };
        let still = match self.known {
            None => false,
            Some((_, still)) => !moved || still && !slides,
        };
        let now = (bounds, still);
        ((self.known != Some(now)).then_some(now), moved || !still)
    }
}

impl Widget<Message, Theme, Renderer> for Hole {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<Last>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(Last::default())
    }

    fn size(&self) -> Size<Length> {
        Size::new(Fill, Fill)
    }

    fn layout(&mut self, _tree: &mut Tree, _renderer: &Renderer, limits: &layout::Limits) -> layout::Node {
        layout::Node::new(limits.max())
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &iced::Event,
        layout: Layout<'_>,
        _cursor: mouse::Cursor,
        _renderer: &Renderer,
        _clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        _viewport: &Rectangle,
    ) {
        let iced::Event::Window(window::Event::RedrawRequested(now)) = event else {
            return;
        };
        let (says, again) = self.follow(tree.state.downcast_mut(), layout.bounds());
        if let Some((bounds, still)) = says {
            shell.publish(Message::Browser(Event::Placed { tab: self.tab, bounds, still }));
        }
        if again {
            shell.request_redraw_at(*now + motion::SHORT_FRAME);
        }
    }

    fn draw(
        &self,
        _tree: &Tree,
        renderer: &mut Renderer,
        _theme: &Theme,
        _style: &renderer::Style,
        layout: Layout<'_>,
        _cursor: mouse::Cursor,
        _viewport: &Rectangle,
    ) {
        use iced::advanced::Renderer as _;
        let quad = renderer::Quad { bounds: layout.bounds(), ..renderer::Quad::default() };
        renderer.fill_quad(quad, self.color);
    }
}

/// How long the line of the progress takes to do most of the way to where it goes, and to go away.
const PACE: f32 = 0.12;
const LEAVE: f32 = 0.25;

/// The line that grows as a page loads, and goes away once it is there.
struct Progress {
    loading: bool,
    progress: f32,
    color: Color,
    moves: bool,
}

/// What is drawn of it.
#[derive(Debug, Default)]
struct Drawn {
    /// How much of the way, and how much of its color is left; 0: there is no line.
    done: f32,
    light: f32,
    last: Option<Instant>,
}

fn progress<'a>(loading: bool, progress: f32, color: Color, moves: bool) -> Element<'a, Message> {
    Element::new(Progress { loading, progress, color, moves })
}

impl Drawn {
    /// Goes on to `now`; whether it needs another frame.
    fn advance(&mut self, line: &Progress, now: Instant) -> bool {
        let to = if line.loading { line.progress.clamp(0.05, 1.0) } else { 1.0 };
        if line.loading && (self.light < 1.0 || self.done > to + 0.3) {
            // Another page.
            *self = Drawn { light: 1.0, last: self.last, ..Drawn::default() };
        }
        if self.light == 0.0 {
            self.last = None;
            return false;
        }
        let passed = self.last.map_or(0.0, |last| now.saturating_duration_since(last).as_secs_f32());
        self.last = Some(now);
        if !line.moves {
            self.done = to;
            self.light = f32::from(u8::from(line.loading));
        } else if (to - self.done).abs() > 0.004 {
            self.done += (to - self.done) * (1.0 - (-passed / PACE).exp());
        } else {
            self.done = to;
            if !line.loading {
                self.light = (self.light - passed / LEAVE).max(0.0);
            }
        }
        let goes_on = self.done != to || !line.loading && self.light > 0.0;
        if !goes_on {
            // At rest: the next step starts then.
            self.last = None;
        }
        goes_on
    }
}

impl Widget<Message, Theme, Renderer> for Progress {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<Drawn>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(Drawn::default())
    }

    fn size(&self) -> Size<Length> {
        Size::new(Fill, Length::Fixed(LINE))
    }

    fn layout(&mut self, _tree: &mut Tree, _renderer: &Renderer, limits: &layout::Limits) -> layout::Node {
        layout::atomic(limits, Fill, LINE)
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &iced::Event,
        _layout: Layout<'_>,
        _cursor: mouse::Cursor,
        _renderer: &Renderer,
        _clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        _viewport: &Rectangle,
    ) {
        if let iced::Event::Window(window::Event::RedrawRequested(now)) = event
            && tree.state.downcast_mut::<Drawn>().advance(self, *now)
        {
            shell.request_redraw_at(*now + motion::SHORT_FRAME);
        }
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        _theme: &Theme,
        _style: &renderer::Style,
        layout: Layout<'_>,
        _cursor: mouse::Cursor,
        _viewport: &Rectangle,
    ) {
        use iced::advanced::Renderer as _;
        let drawn = tree.state.downcast_ref::<Drawn>();
        let all = layout.bounds();
        if drawn.light > 0.0 {
            let bounds = Rectangle { width: all.width * drawn.done, ..all };
            let color = Color { a: drawn.light, ..self.color };
            renderer.fill_quad(renderer::Quad { bounds, ..renderer::Quad::default() }, color);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(x: f32) -> Rectangle {
        Rectangle { x, y: 90.0, width: 500.0, height: 600.0 }
    }

    /// The frames of a hole that is told what it said, as the app does.
    fn frame(hole: &mut Hole, last: &mut Last, x: f32) -> (bool, bool) {
        let (says, again) = hole.follow(last, at(x));
        hole.known = says.or(hole.known);
        (hole.known.unwrap().1, again)
    }

    #[test]
    fn s7_a_page_waits_for_the_panel_to_stop_and_follows_the_mouse_and_the_window() {
        let window = Size::new(1280.0, 800.0);
        let mut hole = Hole { tab: 1, color: Color::BLACK, known: None, window, dragged: false };
        let mut last = Last::default();
        // It slides in.
        assert!([1200.0, 1000.0, 900.0, 800.0].map(|x| frame(&mut hole, &mut last, x)).iter().all(|it| !it.0));
        assert_eq!(frame(&mut hole, &mut last, 800.0), (true, false), "at rest there are no frames");
        assert_eq!(hole.follow(&mut last, at(800.0)), (None, false));

        // The edge is dragged, and the window changes: it is always seen.
        hole.dragged = true;
        assert!([700.0, 690.0, 680.0].map(|x| frame(&mut hole, &mut last, x).0).iter().all(|seen| *seen));
        hole.dragged = false;
        for (width, x) in [(1290.0, 690.0), (1300.0, 700.0), (1310.0, 710.0)] {
            hole.window.width = width;
            assert!(frame(&mut hole, &mut last, x).0);
        }
        frame(&mut hole, &mut last, 710.0);

        // A jump is followed; a slide is not.
        assert!(frame(&mut hole, &mut last, 500.0).0);
        assert!(!frame(&mut hole, &mut last, 400.0).0);
        assert!(!frame(&mut hole, &mut last, 300.0).0);
        assert!(frame(&mut hole, &mut last, 300.0).0);
    }

    #[test]
    fn s7_the_line_of_the_progress_grows_goes_away_and_rests() {
        let mut line = Progress { loading: false, progress: 0.0, color: Color::BLACK, moves: true };
        let (mut drawn, start) = (Drawn::default(), Instant::now());
        let time = |step: u32| start + Duration::from_millis(16) * step;
        assert!(!drawn.advance(&line, start));
        line.loading = true;
        line.progress = 0.5;
        let frames = (1..200).take_while(|step| drawn.advance(&line, time(*step))).count();
        assert!(frames > 10 && frames < 100, "{frames}");
        assert_eq!((drawn.done, drawn.light), (0.5, 1.0), "it waits there without frames");

        line.loading = false;
        assert!(drawn.advance(&line, time(300)) && drawn.done < 1.0, "it does not jump");
        assert!((301..500).any(|step| !drawn.advance(&line, time(step))));
        assert_eq!(drawn.light, 0.0);

        // With less motion, at once.
        line = Progress { loading: true, moves: false, ..line };
        assert!(!drawn.advance(&line, time(600)) && drawn.done == 0.5);
        line.loading = false;
        assert!(!drawn.advance(&line, time(601)) && drawn.light == 0.0);
    }
}
