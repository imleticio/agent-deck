//! The card with the details of the thread, over the chat (S11): this computer, its folder, the editors,
//! the scripts of its project, its branch and what changed. This has what is read and the card;
//! `menus` has what its rows open, and `scripts` the scripts.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use iced::widget::image::Handle;
use iced::widget::{button, column, container, image, row, rule, text};
use iced::{Center, Element, Fill, Padding, Task};
use talo_core::database::ProjectScript;
use talo_core::diff::{self, Scope, Totals};
use talo_core::editors::{self, Installed, Kind};
use talo_core::github;
use talo_core::worktrees::{self, Branches, Head, NOT_A_REPOSITORY, Worktree};

use crate::by_project::{self, CURRENT_CHECKOUT, head_label};
use crate::icons::{Icon, icon};
use crate::popover::{Key, dropdown};
use crate::split::{self, Room};
use crate::{
    App, CHOOSE_REPOSITORY, Message, Screen, TOP_BAR, folder_name, off_thread, ring, styles, truncate,
};

pub mod apps;
pub mod counts;
mod menus;
mod over_field;
mod reveal;
mod scripts;

pub use menus::{Menu, Pick};
pub use scripts::{ADD_SCRIPT, Script};

pub(crate) use reveal::{Look, reveal};

/// In a thread that was started without a folder.
pub const NO_REPOSITORY: &str = "This thread has no repository";
/// The folder was moved or deleted.
pub const FOLDER_GONE: &str = "The repository folder is no longer available.";
pub const RETRY: &str = "Retry";
/// In the place of what is not known yet, once it takes long.
pub const LOADING: &str = "Loading…";
/// Why the branch cannot be changed.
pub const AGENT_WORKING: &str = "An agent is working in this folder.";

/// The card, and how far from the bar and the edge it is.
const WIDTH: f32 = 280.0;
const EDGE: f32 = 12.0;
const UNDER_BAR: f32 = 8.0;
/// Around its rows.
const AROUND: f32 = 6.0;
const ROW: f32 = 32.0;
/// At the ends of a row, and between its icon and its text.
const SIDE: f32 = 8.0;
const GAP: f32 = 10.0;
const ICON: f32 = 16.0;
/// The part of a row that opens its menu, if the rest does something else.
const CHEVRON: f32 = 28.0;
/// The characters of a text that ends before a chevron.
const CHARS: usize = 29;

/// In a narrower chat what is beside the card would have too little.
pub const ROOM: f32 = 720.0;
/// Between the card and the messages.
const APART: f32 = 16.0;

/// How long a read may take before it is said.
const PATIENCE: Duration = Duration::from_millis(400);

#[derive(Debug, Clone)]
pub enum Event {
    /// The button of the bar.
    Toggle,
    /// What this computer is called.
    Computer(String),
    /// What git has in `folder`, or why it is not known.
    Read { number: u64, folder: String, result: Result<Repository, Fault> },
    /// That read takes long.
    Slow(u64),
    /// What changed in `folder`; `None`: there is nothing to compare it with.
    Counted { number: u64, folder: String, result: Result<Option<Totals>, String> },
    /// The editors that are installed, and their icons, by their ids.
    Apps(Vec<Installed>),
    AppIcons(Vec<(&'static str, Handle)>),
    /// Opens the folder in the editor that is shown.
    OpenFolder,
    Opened(Result<(), String>),
    /// What changed: opens the diff.
    OpenChanges,
    /// Reads all again after an error.
    Retry,
    /// Opens a menu, or closes it.
    Toggled(Menu),
    /// The branches, from the row over the message field.
    BranchesOverField,
    /// With a menu open.
    Key(Key),
    Search(String),
    Pick(Pick),
    /// `folder` is on another branch, or why not.
    Switched { folder: String, result: Result<Head, String> },
    Script(Script),
}

/// What git has in a folder.
#[derive(Debug, Clone)]
pub struct Repository {
    /// The main checkout first.
    pub worktrees: Vec<Worktree>,
    /// The one the folder is in.
    pub here: usize,
    pub branches: Branches,
    /// The name of its origin, if it is on GitHub.
    pub github: Option<String>,
}

impl Repository {
    fn head(&self) -> Option<&Head> {
        self.worktrees.get(self.here).map(|worktree| &worktree.head)
    }
}

/// Why it is not known.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fault {
    /// The folder is not there.
    Gone,
    /// It is in no repository any more.
    NotARepository(String),
    Git(String),
}

/// Which row an error is under.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Under {
    Editor,
    Scripts,
    Branch,
}

/// A read that is asked for often: one at a time of the same thing, and the last one always counts.
#[derive(Debug, Default)]
struct Turn {
    number: u64,
    of: Option<String>,
    again: bool,
}

impl Turn {
    /// The number of the read of `of` that begins; `None`: one is on its way, and another goes after it.
    fn begin(&mut self, of: &str) -> Option<u64> {
        if self.of.as_deref() == Some(of) {
            self.again = true;
            return None;
        }
        Some(self.renew(of))
    }

    /// As [`Turn::begin`], and the one on its way does not count.
    fn renew(&mut self, of: &str) -> u64 {
        self.number += 1;
        self.of = Some(of.to_owned());
        self.again = false;
        self.number
    }

    /// The one on its way does not count.
    fn forget(&mut self) {
        self.number += 1;
        self.of = None;
    }

    /// Read `number` ended: whether another one was asked for. `None`: it does not count.
    fn end(&mut self, number: u64) -> Option<bool> {
        if self.number != number || self.of.take().is_none() {
            return None;
        }
        Some(std::mem::take(&mut self.again))
    }
}

pub(crate) struct Details {
    /// It was asked for where it has no [`ROOM`]: it is there until another thread is.
    asked: bool,
    computer: Option<String>,
    named: bool,
    finder: apps::Finder,
    apps: Vec<Installed>,
    icons: HashMap<&'static str, Handle>,
    /// The editors were looked for, or are being.
    looked: bool,
    looking: bool,
    /// What was read last, by folder and by project: it is shown until it is read again.
    repositories: HashMap<String, Result<Repository, Fault>>,
    totals: HashMap<String, Totals>,
    scripts: HashMap<String, Vec<ProjectScript>>,
    reading: Turn,
    counting: Turn,
    listing: Turn,
    slow: bool,
    menu: Option<menus::Open>,
    /// The last menu is the one of the row over the message field, not of the card.
    menu_over_field: bool,
    /// The folder whose branch is being changed, and the one it goes to.
    switching: Option<(String, String)>,
    trouble: Option<(Under, String)>,
    dialog: Option<scripts::Dialog>,
    /// Scripts being written.
    storing: usize,
}

impl Default for Details {
    fn default() -> Self {
        Self {
            asked: false,
            computer: None,
            named: false,
            finder: apps::installed,
            apps: Vec::new(),
            icons: HashMap::new(),
            looked: false,
            looking: false,
            repositories: HashMap::new(),
            totals: HashMap::new(),
            scripts: HashMap::new(),
            reading: Turn::default(),
            counting: Turn::default(),
            listing: Turn::default(),
            slow: false,
            menu: None,
            menu_over_field: false,
            switching: None,
            trouble: None,
            dialog: None,
            storing: 0,
        }
    }
}

impl Details {
    pub(crate) fn has_dialog(&self) -> bool {
        self.dialog.is_some()
    }

    pub(crate) fn is_storing(&self) -> bool {
        self.storing > 0
    }

    /// Another thread is shown.
    pub(crate) fn hold(&mut self) {
        self.asked = false;
        self.menu = None;
        self.trouble = None;
        self.slow = false;
    }
}

impl App {
    /// The app that looks for the editors with `finder`, for tests.
    pub fn with_app_finder(mut self, finder: apps::Finder) -> Self {
        self.details.finder = finder;
        self
    }

    pub(crate) fn details_event(&mut self, event: Event) -> Task<Message> {
        match event {
            Event::Toggle => return self.toggle_details(),
            Event::Computer(name) => self.details.computer = Some(name),
            Event::Read { number, folder, result } => {
                let Some(again) = self.details.reading.end(number) else {
                    return Task::none();
                };
                self.details.slow = false;
                let mut tasks = vec![self.folder_read(&folder, result)];
                if again {
                    tasks.push(self.read_folder(&folder));
                }
                return Task::batch(tasks);
            }
            Event::Slow(number) => {
                let reading = &self.details.reading;
                self.details.slow |= reading.number == number && reading.of.is_some();
            }
            Event::Counted { number, folder, result } => {
                let Some(again) = self.details.counting.end(number) else {
                    return Task::none();
                };
                match result {
                    Ok(Some(totals)) => {
                        self.details.totals.insert(folder.clone(), totals);
                    }
                    Ok(None) => {
                        self.details.totals.remove(&folder);
                    }
                    // The ones before are better than none.
                    Err(_) => {}
                }
                if again {
                    return self.count_changes(&folder);
                }
            }
            Event::Apps(apps) => {
                self.details.looking = false;
                self.details.apps = apps;
                self.mark_used();
                return self.draw_app_icons();
            }
            Event::AppIcons(icons) => self.details.icons.extend(icons),
            Event::OpenFolder => {
                if let Some(app) = self.editor() {
                    let id = app.editor.id;
                    return self.open_in(id);
                }
            }
            Event::Opened(result) => {
                if let Err(error) = result {
                    self.details.trouble = Some((Under::Editor, format!("Could not open it: {error}")));
                }
            }
            Event::OpenChanges => return self.open_diff(Scope::All),
            Event::Retry => {
                let Some(folder) = self.shown_folder().map(str::to_owned) else {
                    return Task::none();
                };
                self.details.reading.forget();
                self.details.counting.forget();
                return Task::batch([self.read_folder(&folder), self.count_changes(&folder)]);
            }
            Event::Toggled(menu) => return self.toggle_menu(menu, false),
            Event::BranchesOverField => return self.toggle_menu(Menu::Branches, true),
            Event::Key(key) => return self.menu_key(key),
            Event::Search(query) => return self.search_menu(query),
            Event::Pick(pick) => return self.pick_detail(pick),
            Event::Switched { folder, result } => return self.switched(&folder, result),
            Event::Script(event) => return self.script_event(event),
        }
        Task::none()
    }

    fn toggle_details(&mut self) -> Task<Message> {
        let shown = self.details_shown_now();
        self.details.menu = None;
        self.details.asked = !shown && !self.has_details_room();
        if self.details_visible() == !shown {
            return self.details_shown();
        }
        let write = self.change_background(|preference| preference.details_visible = !shown);
        if shown { write } else { Task::batch([write, self.details_shown()]) }
    }

    /// Whether the card is asked for.
    pub fn details_visible(&self) -> bool {
        self.chat_background.details_visible
    }

    /// Whether it is seen: it is asked for, and the chat has room for it or it was asked for there.
    pub fn details_shown_now(&self) -> bool {
        self.details_visible() && (self.details.asked || self.has_details_room())
    }

    fn has_details_room(&self) -> bool {
        let sidebar = self.sidebar_width().map_or(0.0, |width| width + 1.0);
        self.window_size.width - sidebar - self.side_widths().beside >= ROOM
    }

    /// `content`, a [`crate::centered`] column of the chat, which goes aside for the card. Asked for where
    /// it has no room, the card is over it.
    pub(crate) fn beside_card<'a>(&self, content: impl Into<Element<'a, Message>>) -> Element<'a, Message> {
        let room = Room { taken: WIDTH + EDGE + APART - crate::CHAT_SIDE, column: crate::CHAT_WIDTH };
        let open = self.details_visible() && self.has_details_room();
        split::aside(content, room, open, self.moves())
    }

    /// The project of what is shown, whose scripts the card has.
    pub(crate) fn details_project(&self) -> Option<&str> {
        let project = match &self.chat {
            Some(chat) => chat.conversation.project_id.as_deref(),
            None => self.draft().and(self.selected_project.as_deref()),
        };
        project.filter(|id| self.project(id).is_some())
    }

    /// It is seen, another thread is shown, or its folder may have changed: read it again.
    pub(crate) fn details_shown(&mut self) -> Task<Message> {
        let mut tasks = Vec::new();
        if !std::mem::replace(&mut self.details.named, true) {
            tasks.push(Task::perform(talo_core::computer::name(), |name| {
                Message::Details(Event::Computer(name))
            }));
        }
        if !self.details.looked {
            tasks.push(self.look_for_apps());
        }
        if let Some(folder) = self.shown_folder().map(str::to_owned) {
            tasks.push(self.read_folder(&folder));
            tasks.push(self.count_changes(&folder));
        }
        tasks.push(self.read_scripts());
        Task::batch(tasks)
    }

    /// Reads what the row over the message field of a new thread shows, when the card does not. `None`:
    /// there is none, or it has no folder.
    pub(crate) fn place_shown(&mut self) -> Option<Task<Message>> {
        self.draft()?;
        let folder = self.shown_folder()?.to_owned();
        Some(self.read_folder(&folder))
    }

    fn read_folder(&mut self, folder: &str) -> Task<Message> {
        let Some(number) = self.details.reading.begin(folder) else {
            return Task::none();
        };
        let known = self.details.repositories.contains_key(folder);
        let folder = folder.to_owned();
        let read = Task::perform(
            async move {
                let result = read(Path::new(&folder)).await;
                (folder, result)
            },
            move |(folder, result)| Message::Details(Event::Read { number, folder, result }),
        );
        if known {
            return read;
        }
        let slow = Task::perform(worktrees::pause(PATIENCE), move |()| {
            Message::Details(Event::Slow(number))
        });
        Task::batch([read, slow])
    }

    fn folder_read(&mut self, folder: &str, result: Result<Repository, Fault>) -> Task<Message> {
        let mut tasks = Vec::new();
        match &result {
            // Git may have been busy: what it said before is better.
            Err(Fault::Git(_))
                if matches!(self.details.repositories.get(folder), Some(Ok(_))) =>
            {
                return Task::none();
            }
            Err(_) => {}
            Ok(repository) => {
                if let Some(head) = repository.head() {
                    tasks.push(self.folder_is_on(folder, &head.clone()));
                }
                tasks.push(self.tell_the_tree(repository.worktrees.clone()));
            }
        }
        self.details.repositories.insert(folder.to_owned(), result);
        self.mark_used();
        Task::batch(tasks)
    }

    /// The sidebar shows what was just read, if they are the worktrees of the project of the thread.
    fn tell_the_tree(&mut self, worktrees: Vec<Worktree>) -> Task<Message> {
        let project = self.details_project().and_then(|id| self.project(id));
        let main = worktrees.first().map(|worktree| worktree.path.as_path());
        let theirs = |root: &String| Some(Path::new(root)) == main;
        let project = project.filter(|project| project.root_path.as_ref().is_some_and(theirs));
        let Some(project) = project.map(|project| project.id.clone()) else {
            return Task::none();
        };
        self.tree_event(by_project::Event::Listed { project, result: Ok(worktrees) })
    }

    /// `folder` is on `head`: so are the new thread and the threads that are there.
    fn folder_is_on(&mut self, folder: &str, head: &Head) -> Task<Message> {
        // A commit may be stored with more characters.
        let is_on = |branch: &str| match head {
            Head::Branch(name) => branch == name,
            Head::Detached(commit) => branch.starts_with(commit.as_str()),
        };
        let (Head::Branch(name) | Head::Detached(name)) = head;
        let draft = self.draft.as_mut().and_then(|draft| draft.repository.as_mut());
        if let Some(repository) = draft.filter(|it| it.path == folder && !is_on(&it.branch)) {
            repository.branch.clone_from(name);
        }
        let open = self.chat.iter_mut().chain(self.background.values_mut());
        let threads = open.map(|chat| &mut chat.conversation).chain(self.sidebar.conversations_mut());
        let mut moved = false;
        for thread in threads {
            let here = thread.repository_path.as_deref() == Some(folder);
            if here && !thread.branch.as_deref().is_some_and(is_on) {
                thread.branch = Some(name.clone());
                moved = true;
            }
        }
        let (Some(core), true) = (self.core.clone(), moved) else {
            return Task::none();
        };
        let (folder, name) = (folder.to_owned(), name.clone());
        // Read again the next time if it is not stored.
        Task::future(async move { core.move_to_branch(folder, name).await }).discard()
    }

    fn count_changes(&mut self, folder: &str) -> Task<Message> {
        let Some(number) = self.details.counting.begin(folder) else {
            return Task::none();
        };
        let folder = folder.to_owned();
        Task::perform(
            async move {
                let result = diff::totals(PathBuf::from(&folder)).await;
                (folder, result.map_err(|error| error.to_string()))
            },
            move |(folder, result)| Message::Details(Event::Counted { number, folder, result }),
        )
    }

    /// Looks for the editors, unless they are being looked for.
    fn look_for_apps(&mut self) -> Task<Message> {
        if std::mem::replace(&mut self.details.looking, true) {
            return Task::none();
        }
        self.details.looked = true;
        Task::perform(off_thread(self.details.finder), |apps| {
            Message::Details(Event::Apps(apps.unwrap_or_default()))
        })
    }

    /// Draws the icons that are not there yet, out of the window's thread.
    fn draw_app_icons(&self) -> Task<Message> {
        let new = self.details.apps.iter().filter(|app| !self.details.icons.contains_key(app.editor.id));
        let new: Vec<_> = new.map(|app| (app.editor.id, app.path.clone())).collect();
        if new.is_empty() {
            return Task::none();
        }
        let draw = move || {
            let icons = new.into_iter().filter_map(|(id, path)| Some((id, apps::icon(&path)?)));
            icons.collect::<Vec<_>>()
        };
        Task::perform(off_thread(draw), |icons| {
            Message::Details(Event::AppIcons(icons.unwrap_or_default()))
        })
    }

    /// The editor that the folder opens in: the last one chosen, or the first one that is found.
    pub fn editor(&self) -> Option<&Installed> {
        let apps = &self.details.apps;
        let last = self.chat_background.editor.as_deref();
        apps.iter().find(|app| Some(app.editor.id) == last).or(apps.first())
    }

    /// Opens the folder in the editor `id`, which is the one to open it in from then on.
    fn open_in(&mut self, id: &'static str) -> Task<Message> {
        let app = self.details.apps.iter().find(|app| app.editor.id == id);
        let (Some(app), Some(folder)) = (app, self.shown_folder()) else {
            return Task::none();
        };
        let (bundle, folder) = (app.bundle, PathBuf::from(folder));
        self.details.trouble = None;
        let open = Task::perform(async move { editors::open(bundle, &folder).await }, |result| {
            Message::Details(Event::Opened(result.map_err(|error| error.to_string())))
        });
        if self.chat_background.editor.as_deref() == Some(id) {
            return open;
        }
        let write = self.change_background(|preference| preference.editor = Some(id.to_owned()));
        Task::batch([open, write])
    }

    /// Whether an agent works in `folder`, or a thread that will is being created.
    fn agent_works_in(&self, folder: &str) -> bool {
        let threads = self.chats().map(|chat| &chat.conversation).chain(self.sidebar.recent_chats());
        let sides = &self.side.side_chat;
        let works = |id: &String| self.running.contains_key(id) || sides.is_creating_for(id);
        let mut threads = threads.filter(|thread| works(&thread.id));
        let draft = self.draft.as_ref().and_then(|draft| draft.repository.as_ref());
        threads.any(|thread| thread.repository_path.as_deref() == Some(folder))
            || self.creating.is_some() && draft.is_some_and(|it| it.path == folder)
    }

    /// The branch of the folder that is shown is being changed: an agent would begin in the middle.
    pub(crate) fn is_switching(&self) -> bool {
        let switching = self.details.switching.as_ref().map(|(folder, _)| folder.as_str());
        switching.is_some() && switching == self.shown_folder()
    }

    /// The card, under the bar at the right of the chat.
    pub(crate) fn details_view(&self) -> Element<'_, Message> {
        let look = Look {
            open: self.details_shown_now(),
            there: self.screen == Screen::Chat && self.core.is_some() && self.error.is_none(),
            enters: false,
            moves: self.moves(),
            // Where its button is.
            from_right: Some(if self.side_panel_open() { 16.0 } else { 88.0 }),
        };
        let card = container(self.card_view()).width(WIDTH).id("details");
        container(reveal(card, styles::floating_card(self.palette), look))
            .align_right(Fill)
            .padding(Padding::from([0.0, EDGE]).top(TOP_BAR + UNDER_BAR))
            .into()
    }

    fn card_view(&self) -> Element<'_, Message> {
        let p = self.palette;
        let computer = self.details.computer.as_deref().unwrap_or_default();
        let mut first = column![self.quiet_line(Icon::Laptop, truncate(computer, CHARS + 3))];
        let mut second = None;
        match self.shown_folder() {
            None if self.chat.is_some() => {
                first = first.push(self.quiet_line(Icon::Folder, NO_REPOSITORY.to_owned()));
            }
            None => {
                let choose = self.card_line(
                    icon(Icon::Folder, ICON, p.muted_foreground),
                    text(CHOOSE_REPOSITORY).size(13).into(),
                    None,
                );
                first = first.push(self.pressed(choose, false, Some(Message::PickRepository)));
            }
            Some(folder) => match self.details.repositories.get(folder) {
                Some(Err(Fault::Gone)) => first = first.push(self.fault_view(FOLDER_GONE)),
                known => {
                    let repository = known.and_then(|known| known.as_ref().ok());
                    let fault = known.and_then(|known| known.as_ref().err());
                    if fault.is_none() {
                        first = first.push(self.checkout_view(folder, repository));
                    }
                    first = first.push(self.editor_view()).push(self.scripts_view());
                    second = Some(match fault {
                        Some(Fault::NotARepository(error) | Fault::Git(error)) => self.fault_view(error),
                        _ => column![
                            self.card_branch_view(folder, repository),
                            self.details.totals.get(folder).map(|totals| self.changes_view(folder, totals)),
                        ]
                        .into(),
                    });
                }
            },
        }
        let line = second.is_some().then(|| {
            rule::horizontal(1).style(styles::divider(styles::over(p.card, p.border)))
        });
        let second = second.map(|second| container(second).padding(AROUND));
        column![container(first).padding(AROUND), line, second].into()
    }

    /// An icon, a text and what is at the end of a row.
    fn card_line<'a>(
        &self,
        mark: Element<'a, Message>,
        label: Element<'a, Message>,
        end: Option<Element<'a, Message>>,
    ) -> Element<'a, Message> {
        let label = container(label).width(Fill).clip(true);
        row![container(mark).center_x(ICON), label, end].spacing(GAP).align_y(Center).into()
    }

    /// A row that is pressed, or not without a message.
    fn pressed<'a>(
        &self,
        line: Element<'a, Message>,
        open: bool,
        press: Option<Message>,
    ) -> Element<'a, Message> {
        button(container(line).center_y(Fill))
            .width(Fill)
            .height(ROW)
            .padding([0.0, SIDE])
            .style(styles::card_row(self.palette, open))
            .on_press_maybe(press)
            .into()
    }

    /// A row that only says something.
    fn quiet_line<'a>(&self, mark: Icon, label: String) -> Element<'a, Message> {
        let color = self.palette.muted_foreground;
        let label = text(label).size(13).color(color).wrapping(text::Wrapping::None);
        container(self.card_line(icon(mark, ICON, color), label.into(), None))
            .height(ROW)
            .align_y(Center)
            .padding([0.0, SIDE])
            .into()
    }

    fn chevron<'a>(&self) -> Element<'a, Message> {
        icon(Icon::ChevronDown, 13.0, self.palette.muted_foreground)
    }

    /// Why nothing more is known, and `Retry`.
    fn fault_view<'a>(&self, reason: &'a str) -> Element<'a, Message> {
        let p = self.palette;
        let retry = button(text(RETRY).size(12))
            .padding([4, 10])
            .style(styles::outline(p))
            .on_press(Message::Details(Event::Retry));
        let reason = text(reason).size(12).color(p.muted_foreground);
        container(column![reason.wrapping(text::Wrapping::WordOrGlyph), retry].spacing(8))
            .width(Fill)
            .padding(Padding::from([6.0, SIDE]))
            .into()
    }

    /// What went wrong with the row over it, if it did.
    fn trouble_view(&self, under: Under) -> Option<Element<'_, Message>> {
        let (_, error) = self.details.trouble.as_ref().filter(|(at, _)| *at == under)?;
        let error = text(error)
            .size(12)
            .color(self.palette.destructive)
            .wrapping(text::Wrapping::WordOrGlyph);
        let left = SIDE + ICON + GAP;
        Some(container(error).padding(Padding::from([2.0, SIDE]).left(left).bottom(6.0)).into())
    }

    /// `row` with the menu `kind` under it while it is open.
    fn with_menu<'a>(&'a self, kind: Menu, row: Element<'a, Message>) -> Element<'a, Message> {
        let menu = self.details.menu.as_ref().filter(|_| self.is_menu(kind));
        dropdown(row, menu.map(|open| self.detail_menu_view(open)), |key| {
            Message::Details(Event::Key(key))
        })
    }

    fn is_menu(&self, kind: Menu) -> bool {
        let menu = self.details.menu.as_ref().filter(|_| !self.details.menu_over_field);
        menu.is_some_and(|open| open.kind == kind)
    }

    fn checkout_view<'a>(
        &'a self,
        folder: &'a str,
        repository: Option<&Repository>,
    ) -> Element<'a, Message> {
        let elsewhere = repository.is_some_and(|repository| repository.here > 0);
        let name = if elsewhere { folder_name(folder) } else { CURRENT_CHECKOUT };
        let name = text(truncate(name, CHARS)).size(13).wrapping(text::Wrapping::None);
        let mark = icon(Icon::Folder, ICON, self.palette.muted_foreground);
        let line = self.card_line(mark, name.into(), Some(self.chevron()));
        let toggle = Message::Details(Event::Toggled(Menu::Checkouts));
        let row = self.pressed(line, self.is_menu(Menu::Checkouts), Some(toggle));
        self.with_menu(Menu::Checkouts, container(row).id("details-checkout").into())
    }

    /// `Open in VS Code`; none until the editors are found.
    fn editor_view(&self) -> Option<Element<'_, Message>> {
        let app = self.editor()?;
        let name = text(format!("Open in {}", app.editor.name)).size(13);
        let line = self.card_line(self.app_icon(app), name.wrapping(text::Wrapping::None).into(), None);
        let open = self.pressed(line, false, Some(Message::Details(Event::OpenFolder)));
        let more = button(container(self.chevron()).center(Fill))
            .width(CHEVRON)
            .height(ROW)
            .padding(0)
            .style(styles::card_row(self.palette, self.is_menu(Menu::Editors)))
            .on_press(Message::Details(Event::Toggled(Menu::Editors)));
        let row = row![container(open).id("details-open"), container(more).id("details-editors")];
        let row = self.with_menu(Menu::Editors, row.into());
        Some(column![row, self.trouble_view(Under::Editor)].into())
    }

    /// Its own icon, or one of its kind until it is drawn.
    fn app_icon<'a>(&self, app: &Installed) -> Element<'a, Message> {
        if let Some(picture) = self.details.icons.get(app.editor.id) {
            // Around it there is some air.
            return image(picture.clone()).width(ICON + 2.0).height(ICON + 2.0).into();
        }
        let kind = match app.editor.kind {
            Kind::Editor => Icon::External,
            Kind::Terminal => Icon::Shell,
            Kind::Files => Icon::FolderOpen,
        };
        icon(kind, ICON, self.palette.muted_foreground)
    }

    /// The branch of the folder, as it is known: read now, or as it was when its thread was.
    fn branch_name(&self, folder: &str, repository: Option<&Repository>) -> Option<String> {
        if let Some((_, branch)) = self.details.switching.as_ref().filter(|(at, _)| at == folder) {
            return Some(branch.clone());
        }
        if let Some(head) = repository.and_then(Repository::head) {
            return Some(head_label(head));
        }
        match &self.chat {
            Some(chat) => chat.conversation.branch.clone(),
            None => self.draft()?.repository.as_ref()?.branch().map(str::to_owned),
        }
    }

    fn card_branch_view<'a>(
        &'a self,
        folder: &'a str,
        repository: Option<&Repository>,
    ) -> Element<'a, Message> {
        let p = self.palette;
        let name = self.branch_name(folder, repository);
        let loading = || self.details.slow.then(|| LOADING.to_owned());
        let known = name.is_some();
        let name = name.or_else(loading).unwrap_or_default();
        let switching = self.details.switching.as_ref().is_some_and(|(at, _)| at == folder);
        let dim = !known || switching || self.agent_works_in(folder);
        let name = text(truncate(&name, CHARS))
            .size(13)
            .wrapping(text::Wrapping::None)
            .color(if dim { p.muted_foreground } else { p.foreground });
        let end = if switching {
            ring::spinner(13.0, p.muted_foreground, self.moves())
        } else {
            self.chevron()
        };
        let line = self.card_line(icon(Icon::Branch, ICON, p.muted_foreground), name.into(), Some(end));
        let toggle = Message::Details(Event::Toggled(Menu::Branches));
        let row = self.pressed(line, self.is_menu(Menu::Branches), (!switching).then_some(toggle));
        let row = self.with_menu(Menu::Branches, container(row).id("details-branch").into());
        let here = !self.details.menu_over_field;
        column![row, here.then(|| self.trouble_view(Under::Branch)).flatten()].into()
    }

    /// `Changes vs. origin/main  +2,072 −132`.
    fn changes_view<'a>(&self, folder: &'a str, totals: &Totals) -> Element<'a, Message> {
        let p = self.palette;
        let numbers = [totals.added, totals.removed];
        let taken = counts::width(totals.added, totals.removed);
        // What `Changes` and the spaces around leave to the name of the base.
        let room = WIDTH - 2.0 * (AROUND + SIDE) - ICON - 2.0 * GAP - taken - 58.0;
        let chars = (room / 6.6).max(4.0) as usize;
        let label = |content: String| text(content).size(13).wrapping(text::Wrapping::None);
        let base = label(truncate(&format!("vs. {}", totals.base), chars)).color(p.muted_foreground);
        let words = row![label("Changes".to_owned()), base].spacing(6);
        let numbers = counts::counts(folder, numbers, [p.done, p.failed], self.moves());
        let mark = icon(Icon::Diff, ICON, p.muted_foreground);
        let line = self.card_line(mark, words.into(), Some(numbers));
        let row = self.pressed(line, false, Some(Message::Details(Event::OpenChanges)));
        container(row).id("details-changes").into()
    }
}

/// What git has in `folder`.
async fn read(folder: &Path) -> Result<Repository, Fault> {
    let place = folder.to_owned();
    let place = off_thread(move || place.is_dir().then(|| worktrees::resolved(&place))).await;
    let Some(place) = place.flatten() else {
        return Err(Fault::Gone);
    };
    let fault = |error: talo_core::errors::AppError| match error.kind {
        NOT_A_REPOSITORY => {
            Fault::NotARepository("This folder is not a Git repository any more.".to_owned())
        }
        _ => Fault::Git(error.to_string()),
    };
    let worktrees = worktrees::worktrees(folder).await.map_err(fault)?;
    let branches = worktrees::branches(folder).await.map_err(fault)?;
    let paths = worktrees.iter().map(|worktree| worktree.path.as_path());
    let here = worktrees::innermost(&place, paths).unwrap_or(0);
    let github = github::repository_name(folder).await;
    Ok(Repository { worktrees, here, branches, github })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn s11_a_read_asked_for_often_goes_one_at_a_time_and_the_last_one_counts() {
        let mut turn = Turn::default();
        let first = turn.begin("a").unwrap();
        assert_eq!((turn.begin("a"), turn.begin("a")), (None, None));
        assert_eq!(turn.end(first), Some(true), "one more after it");
        let second = turn.begin("a").unwrap();
        // Another folder does not wait, and the answer of the one before is late.
        let third = turn.begin("b").unwrap();
        assert_eq!(turn.end(second), None);
        assert_eq!(turn.end(third), Some(false));
        assert_eq!(turn.end(third), None);
        let fourth = turn.begin("b").unwrap();
        turn.forget();
        assert_eq!(turn.end(fourth), None);
    }
}
