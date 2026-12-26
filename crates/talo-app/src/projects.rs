//! Projects are folders of git repositories (HU #38): adding and removing them, the ones whose folder
//! is gone, and the menus that filter the threads by project and choose the one of a new thread.
//! What a repository is, and which threads a project takes, is talo-core's.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use iced::futures::Stream;
use iced::widget::{button, column, container, operation, row, scrollable, space, text};
use iced::{Center, Element, Fill, Padding, Task};
use talo_core::errors::AppError;
use talo_core::models::{Conversation, Project, ProjectFolder};
use talo_core::worktrees::NOT_A_REPOSITORY;

use crate::by_project::watch;
use crate::delete_dialog::CANCEL;
use crate::give_way;
use crate::icons::{Icon, icon};
use crate::popover::{Key, popover};
use crate::project_tile::{self, Art, Tile};
use crate::sidebar::IconAction;
use crate::{
    App, DraftRepository, Message, ProjectEntry, Screen, Sidebar, load_sidebar, medium, off_thread,
    paste_dialog, project_click, repository_label, styles, truncate,
};

pub const ADD_PROJECT: &str = "Add project…";
pub const CHOOSE_FOLDER: &str = "Choose folder…";
pub const REMOVE_PROJECT: &str = "Remove project";
/// The ids of the buttons over the line of a project.
pub const REMOVE_HERE: &str = "remove-project";
pub const CHOOSE_FOLDER_HERE: &str = "choose-folder";
pub const REMOVE: &str = "Remove";
/// The filter of the threads without a project chosen.
pub const ALL_PROJECTS: &str = "All projects";
/// Next to `Choose repository` in a new thread.
pub const CHOOSE_PROJECT: &str = "Choose project";
/// A project from before they had a folder.
pub const NO_FOLDER: &str = "No folder";
/// One whose folder was deleted or moved.
pub const NOT_FOUND: &str = "Folder not found";
/// What the list says when the project of the filter has no threads.
pub const NO_THREADS: &str = "No threads in this project";

/// Characters of a name in a menu.
const NAME_CHARS: usize = 34;
const ITEM: f32 = 32.0;
/// How much of a long list is seen.
const SEEN: f32 = 9.0 * ITEM;

/// `Not a Git repository: ~/Downloads`
pub fn not_a_repository(folder: &Path) -> String {
    let folder = repository_label(&folder.to_string_lossy(), None);
    format!("Not a Git repository: {folder}")
}

/// `Project already added: ~/dev/api`
pub fn already_added(root: &str) -> String {
    format!("Project already added: {}", repository_label(root, None))
}

/// What is asked before removing a project with `agents` running or with `scripts`.
pub fn removal(agents: usize, scripts: usize) -> String {
    let scripts = match scripts {
        0 => String::new(),
        1 => " Its script is deleted.".to_owned(),
        many => format!(" Its {many} scripts are deleted."),
    };
    let (agents, keep) = match agents {
        0 => return format!("Remove this project?{scripts}"),
        1 => ("1 agent is".to_owned(), "The agent keeps"),
        many => (format!("{many} agents are"), "The agents keep"),
    };
    format!("{agents} running in this project. Remove it anyway? {keep} running.{scripts}")
}

/// The control of a menu with the projects.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Control {
    /// Over the threads: which ones are listed.
    Filter,
    /// In a new thread: where it is created.
    Draft,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Pick {
    AllProjects,
    Project(String),
    /// For a project without one.
    ChooseFolder(String),
    Add,
}

#[derive(Debug, Clone)]
pub enum Event {
    /// Cmd+O or `Add project…`: open the folder picker.
    Add,
    /// `Choose folder…` of a project without one.
    ChooseFolder(String),
    /// The picker closed: the folder, or `None` if cancelled. `project`: whose it will be; `None`: a
    /// new one's.
    Picked {
        project: Option<String>,
        folder: Option<PathBuf>,
    },
    /// The folder was taken, was another project's, or what to say instead.
    Taken(Result<ProjectFolder, String>),
    Toggle(Control),
    /// With a menu open.
    Key(Key),
    Pick(Pick),
    /// `Remove project`: asks first if agents are running in it or if it has scripts.
    Remove(String),
    /// How many scripts it has, or why they could not be read.
    Counted { project: String, result: Result<usize, String> },
    CancelRemove,
    ConfirmRemove,
    /// It was removed, or why not.
    Removed {
        project: String,
        result: Result<(), String>,
    },
    /// The branch of the folder of a project proposed for a new thread, or why it is not known.
    Proposed {
        path: String,
        result: Result<DraftRepository, String>,
    },
    /// The project of the repository chosen for a new thread.
    Belongs {
        path: String,
        project: String,
    },
    /// The projects whose folder is not there ([`missing_folders`]).
    Missing(Vec<String>),
    /// The icon of the repository of a project, if it has one.
    Icon { project: String, icon: Option<Art> },
}

/// An option of a menu: its label, a note, and what it does (`None`: nothing).
type Choice = (String, Option<&'static str>, Option<Pick>);

#[derive(Debug)]
struct Menu {
    control: Control,
    marked: usize,
}

#[derive(Debug, Default)]
pub(crate) struct Projects {
    menu: Option<Menu>,
    /// Only the threads of this project are listed.
    filter: Option<String>,
    missing: HashSet<String>,
    /// The icon of each project whose folder was looked at, or is being looked at, with that folder.
    icons: HashMap<String, (String, Option<Art>)>,
    /// The project whose removal is asked, and how many scripts go with it.
    removing: Option<(String, usize)>,
    /// Folders being taken and projects being removed.
    storing: usize,
    /// The projects that got a folder and the ones removed since the app started: a list read before
    /// is not shown.
    taken: HashSet<String>,
    removed: HashSet<String>,
}

impl Projects {
    pub(crate) fn has_dialog(&self) -> bool {
        self.removing.is_some()
    }

    pub(crate) fn is_storing(&self) -> bool {
        self.storing > 0
    }

    pub(crate) fn is_open(&self) -> bool {
        self.menu.is_some()
    }

    pub(crate) fn close(&mut self) {
        self.menu = None;
    }

    /// Whether `sidebar` was read before the last change of the projects.
    pub(crate) fn is_older(&self, sidebar: &Sidebar) -> bool {
        let folder = |id: &String| {
            let project = sidebar
                .projects
                .iter()
                .find(|entry| entry.project.id == *id);
            project.is_some_and(|entry| entry.project.root_path.is_some())
        };
        let removed = |entry: &ProjectEntry| self.removed.contains(&entry.project.id);
        !self.taken.iter().all(folder) || sidebar.projects.iter().any(removed)
    }

    /// The project of the filter and whether a thread is of it.
    pub(crate) fn lists(&self, conversation: &Conversation) -> bool {
        self.filter.is_none() || conversation.project_id == self.filter
    }
}

impl App {
    pub(crate) fn project(&self, id: &str) -> Option<&Project> {
        let mut projects = self.sidebar.projects.iter().map(|entry| &entry.project);
        projects.find(|project| project.id == id)
    }

    /// [`NO_FOLDER`], [`NOT_FOUND`], or `None` if its folder is there.
    pub fn folder_problem(&self, project: &Project) -> Option<&'static str> {
        if project.root_path.is_none() {
            return Some(NO_FOLDER);
        }
        self.projects
            .missing
            .contains(&project.id)
            .then_some(NOT_FOUND)
    }

    /// The project whose threads are the only ones listed.
    pub fn project_filter(&self) -> Option<&str> {
        self.projects.filter.as_deref()
    }

    /// The open menu of projects.
    pub fn project_menu(&self) -> Option<Control> {
        self.projects.menu.as_ref().map(|menu| menu.control)
    }

    /// Its options, as shown.
    pub fn project_options(&self) -> Vec<String> {
        let line = |(label, note, _): Choice| match note {
            Some(note) => format!("{label} | {note}"),
            None => label,
        };
        self.choices_of_projects().into_iter().map(line).collect()
    }

    /// What is asked before removing a project, while it is asked.
    pub fn removal_question(&self) -> Option<String> {
        let (project, scripts) = self.projects.removing.as_ref()?;
        Some(removal(self.running_in(project), *scripts))
    }

    /// The projects with a folder, for [`missing_folders`].
    pub fn project_folders(&self) -> Vec<(String, String)> {
        let projects = self.sidebar.projects.iter().map(|entry| &entry.project);
        projects
            .filter_map(|project| Some((project.id.clone(), project.root_path.clone()?)))
            .collect()
    }

    fn running_in(&self, project: &str) -> usize {
        let runs = |id: &&String| {
            let thread = self.sidebar.conversation(id);
            thread.is_some_and(|thread| thread.project_id.as_deref() == Some(project))
        };
        self.running.keys().chain(self.agent_terminals.running()).filter(runs).count()
    }

    /// The project that a new thread is created in, if it is known.
    pub(crate) fn draft_project(&self) -> Option<&Project> {
        self.draft()?;
        self.project(self.selected_project.as_deref()?)
    }

    /// The root of `project`, if a new thread can be created in it.
    fn folder_of(&self, project: &str) -> Option<&str> {
        let project = self.project(project)?;
        if self.folder_problem(project).is_some() {
            return None;
        }
        project.root_path.as_deref()
    }

    pub(crate) fn organize_projects(&mut self, event: Event) -> Task<Message> {
        match event {
            Event::Add => return self.pick_project_folder(None),
            Event::ChooseFolder(project) => return self.pick_project_folder(Some(project)),
            Event::Picked { project, folder } => {
                self.picking_folder = false;
                let (Some(core), Some(folder)) = (self.core.clone(), folder) else {
                    return Task::none();
                };
                self.notice = None;
                self.projects.storing += 1;
                return Task::perform(
                    async move {
                        let taken = match project {
                            Some(project) => {
                                core.choose_project_folder(project, folder.clone()).await
                            }
                            None => core.add_project(folder.clone()).await,
                        };
                        taken.map_err(|error| take_error(&folder, &error))
                    },
                    |result| Message::Projects(Event::Taken(result)),
                );
            }
            Event::Taken(result) => {
                self.projects.storing -= 1;
                let task = self.folder_taken(result);
                return Task::batch([task, self.close_if_asked()]);
            }
            Event::Toggle(control) => {
                if self.project_menu() == Some(control) {
                    self.projects.menu = None;
                    return Task::none();
                }
                if self.has_dialog() || self.sidebar.projects.is_empty() {
                    return Task::none();
                }
                self.choices.close();
                self.projects.menu = Some(Menu { control, marked: 0 });
                let current = match control {
                    Control::Filter => &self.projects.filter,
                    Control::Draft => &self.selected_project,
                };
                let current = current.clone().map_or(Pick::AllProjects, Pick::Project);
                let options = self.choices_of_projects();
                let place = options
                    .iter()
                    .position(|(_, _, pick)| *pick == Some(current.clone()));
                if let Some(menu) = &mut self.projects.menu {
                    menu.marked = place.unwrap_or(0);
                }
                for session in self.sessions_mut() {
                    session.set_focused(false);
                }
            }
            Event::Key(Key::Escape) => self.projects.menu = None,
            Event::Key(Key::Enter) => {
                let marked = self.projects.menu.as_ref().map_or(0, |menu| menu.marked);
                let option = self.choices_of_projects().into_iter().nth(marked);
                if let Some((_, _, Some(pick))) = option {
                    return self.pick_project(pick);
                }
            }
            Event::Key(key) => {
                let last = self.choices_of_projects().len().saturating_sub(1);
                if let Some(menu) = &mut self.projects.menu {
                    menu.marked = match key {
                        Key::Up => menu.marked.saturating_sub(1),
                        Key::Down => (menu.marked + 1).min(last),
                        _ => menu.marked,
                    };
                }
            }
            Event::Pick(pick) => return self.pick_project(pick),
            Event::Remove(project) => {
                if self.has_dialog() || self.project(&project).is_none() {
                    return Task::none();
                }
                let Some(core) = self.core.clone() else {
                    return Task::none();
                };
                // Its scripts were written by hand and go with it.
                return Task::perform(
                    async move {
                        let scripts = core.project_scripts(project.clone()).await;
                        let result = scripts.map(|scripts| scripts.len());
                        (project, result.map_err(|error| error.to_string()))
                    },
                    |(project, result)| Message::Projects(Event::Counted { project, result }),
                );
            }
            Event::Counted { project, result } => {
                if self.has_dialog() || self.project(&project).is_none() {
                    return Task::none();
                }
                let scripts = match result {
                    Ok(scripts) => scripts,
                    Err(error) => {
                        self.notice = Some(format!("Could not remove the project: {error}"));
                        return Task::none();
                    }
                };
                if self.running_in(&project) == 0 && scripts == 0 {
                    return self.remove_project(project);
                }
                self.projects.menu = None;
                self.projects.removing = Some((project, scripts));
                return self.release_keyboard();
            }
            Event::CancelRemove => self.projects.removing = None,
            Event::ConfirmRemove => {
                if let Some((project, _)) = self.projects.removing.take() {
                    return self.remove_project(project);
                }
            }
            Event::Removed { project, result } => {
                self.projects.storing -= 1;
                match result {
                    Ok(()) => self.forget_project(&project),
                    Err(error) => self.notice = Some(error),
                }
                return self.close_if_asked();
            }
            Event::Proposed { path, result } => {
                let Some(draft) = &mut self.draft else {
                    return Task::none();
                };
                // Another one was chosen meanwhile.
                if draft
                    .repository
                    .as_ref()
                    .is_none_or(|shown| shown.path != path)
                {
                    return Task::none();
                }
                match result {
                    Ok(repository) => draft.repository = Some(repository),
                    Err(error) => {
                        draft.repository = None;
                        if draft.chosen && self.chat.is_none() {
                            self.notice = Some(error);
                        }
                        return self.place_draft();
                    }
                }
            }
            Event::Belongs { path, project } => {
                let shown = self.draft().and_then(|draft| draft.repository.as_ref());
                if shown.is_some_and(|shown| shown.path == path) && self.project(&project).is_some()
                {
                    self.selected_project = Some(project);
                }
            }
            Event::Missing(missing) => {
                self.projects.missing = missing.into_iter().collect();
                // Looked for again when their folder is back.
                let missing = &self.projects.missing;
                self.projects.icons.retain(|project, _| !missing.contains(project));
            }
            Event::Icon { project, icon } => {
                if let Some((_, shown)) = self.projects.icons.get_mut(&project) {
                    *shown = icon;
                }
            }
        }
        Task::none()
    }

    /// Opens the folder picker, one at a time.
    fn pick_project_folder(&mut self, project: Option<String>) -> Task<Message> {
        if self.core.is_none() || self.picking_folder || self.has_dialog() {
            return Task::none();
        }
        self.picking_folder = true;
        self.projects.menu = None;
        Task::perform(
            async {
                let picked = rfd::AsyncFileDialog::new().pick_folder().await;
                picked.map(|folder| folder.path().to_path_buf())
            },
            move |folder| Message::Projects(Event::Picked { project, folder }),
        )
    }

    fn folder_taken(&mut self, result: Result<ProjectFolder, String>) -> Task<Message> {
        // What came of it is said in the chat.
        self.screen = Screen::Chat;
        match result {
            Err(error) => {
                self.notice = Some(error);
                Task::none()
            }
            Ok(ProjectFolder::Existing(project)) => {
                self.notice = project.root_path.as_deref().map(already_added);
                self.choose_project(&project.id)
            }
            Ok(ProjectFolder::Added(project)) => {
                self.notice = None;
                let id = project.id.clone();
                self.projects.taken.insert(id.clone());
                let mut projects = self.sidebar.projects.iter_mut();
                match projects.find(|entry| entry.project.id == id) {
                    Some(entry) => entry.project = project,
                    None => self.sidebar.projects.push(ProjectEntry {
                        project,
                        conversations: Vec::new(),
                    }),
                }
                // With the threads it took.
                Task::batch([self.choose_project(&id), self.reload_sidebar()])
            }
        }
    }

    pub(crate) fn reload_sidebar(&self) -> Task<Message> {
        match self.core.clone() {
            Some(core) => Task::perform(load_sidebar(core), Message::SidebarLoaded),
            None => Task::none(),
        }
    }

    /// Selects `project`, also in the filter if there is one.
    fn choose_project(&mut self, project: &str) -> Task<Message> {
        if let Some(filter) = &mut self.projects.filter {
            project.clone_into(filter);
        }
        self.select_project(Some(project.to_owned()))
    }

    /// The project of the next new thread: the one on screen changes to its folder.
    pub(crate) fn select_project(&mut self, project: Option<String>) -> Task<Message> {
        let folder = project
            .as_deref()
            .and_then(|project| self.folder_of(project));
        let folder = folder.map(str::to_owned);
        let missing = project
            .as_ref()
            .is_some_and(|id| self.projects.missing.contains(id));
        if missing {
            return Task::none();
        }
        self.selected_project = project;
        match folder {
            Some(folder) if self.draft().is_some() => {
                self.notice = self
                    .notice
                    .take()
                    .filter(|said| *said == already_added(&folder));
                self.propose(folder, true)
            }
            _ => Task::none(),
        }
    }

    /// Puts the folder of a project in the draft, and asks for its branch. `chosen`: by the user.
    pub(crate) fn propose(&mut self, path: String, chosen: bool) -> Task<Message> {
        let Some(draft) = &mut self.draft else {
            return Task::none();
        };
        draft.chosen |= chosen;
        if draft
            .repository
            .as_ref()
            .is_none_or(|shown| shown.path != path)
        {
            draft.repository = Some(DraftRepository {
                path: path.clone(),
                branch: String::new(),
            });
        }
        Task::perform(
            async move {
                let result = talo_core::git::git_repository(path.clone()).await;
                (path, result.map(DraftRepository::from))
            },
            |(path, result)| Message::Projects(Event::Proposed { path, result }),
        )
    }

    /// Proposes the project of the filter in an untouched draft, or the selected one; `None` without
    /// one that has a folder.
    pub(crate) fn propose_project(&mut self) -> Option<Task<Message>> {
        let filter = self
            .projects
            .filter
            .as_deref()
            .and_then(|id| self.project(id));
        if let Some(project) = filter.filter(|project| project.root_path.is_none()) {
            // It has nowhere to propose, but the thread will be there.
            self.selected_project = Some(project.id.clone());
            return None;
        }
        let folder = |project: &Option<String>| {
            let project = project.as_ref()?;
            Some((project.clone(), self.folder_of(project)?.to_owned()))
        };
        let (project, folder) =
            folder(&self.projects.filter).or_else(|| folder(&self.selected_project))?;
        self.selected_project = Some(project);
        Some(self.propose(folder, false))
    }

    /// A new thread with a repository is in the project of that repository; without one, in none. A
    /// project without a folder stays with any, and one whose folder is gone has no new threads.
    pub(crate) fn place_draft(&mut self) -> Task<Message> {
        let missing = self
            .selected_project
            .take_if(|id| self.projects.missing.contains(id));
        if let (Some(id), Some(draft)) = (missing, &mut self.draft) {
            let mut projects = self.sidebar.projects.iter().map(|entry| &entry.project);
            let root = projects.find(|project| project.id == id);
            let root = root.and_then(|project| project.root_path.as_ref());
            draft
                .repository
                .take_if(|repository| Some(&repository.path) == root);
        }
        let repository = self
            .draft
            .as_ref()
            .and_then(|draft| draft.repository.as_ref());
        let path = repository.map(|repository| repository.path.clone());
        let root = |project: &Project| project.root_path.clone();
        let selected = self
            .selected_project
            .as_deref()
            .and_then(|id| self.project(id));
        let selected = selected.and_then(root);
        if selected.is_some() && selected != path {
            self.selected_project = None;
        }
        let (Some(core), Some(path)) = (self.core.clone(), path) else {
            return Task::none();
        };
        if selected.as_ref() == Some(&path) || self.sidebar.projects.is_empty() {
            return Task::none();
        }
        Task::future(async move {
            let project = core.project_of(PathBuf::from(&path)).await.ok()??;
            let project = project.id;
            Some(Message::Projects(Event::Belongs { path, project }))
        })
        .then(|message| message.map_or_else(Task::none, Task::done))
    }

    /// Looks for the icons of the projects not looked at yet, once for each folder.
    pub(crate) fn request_icons(&mut self) -> Vec<Task<Message>> {
        let mut looks = Vec::new();
        for (project, root) in self.project_folders() {
            let icons = &mut self.projects.icons;
            let known = icons.get(&project).is_some_and(|(looked, _)| *looked == root);
            if known || self.projects.missing.contains(&project) {
                continue;
            }
            icons.insert(project.clone(), (root.clone(), None));
            let look = off_thread(move || project_tile::find(Path::new(&root)));
            looks.push(Task::perform(look, move |icon| {
                let icon = icon.flatten();
                Message::Projects(Event::Icon { project, icon })
            }));
        }
        looks
    }

    /// The icon of its repository.
    pub fn project_icon(&self, project: &str) -> Option<&Art> {
        self.projects.icons.get(project)?.1.as_ref()
    }

    /// The hue of its letter.
    pub fn project_hue(&self, id: &str) -> Option<f32> {
        let projects = self.sidebar.projects.iter();
        let place = projects.clone().position(|entry| entry.project.id == id)?;
        project_tile::hues(projects.map(|entry| entry.project.id.as_str()))
            .get(place)
            .copied()
    }

    /// Its icon, or its letter; gray if its folder is gone.
    pub(crate) fn project_tile(&self, project: &Project) -> Element<'_, Message> {
        let (id, name) = (project.id.as_str(), project.name.as_str());
        let tile = match self.project_icon(id) {
            _ if self.projects.missing.contains(id) => Tile::Gone { name },
            Some(icon) => Tile::Icon(icon),
            None => Tile::Letter {
                hue: self.project_hue(id).unwrap_or_else(|| project_tile::hue(id)),
                name,
            },
        };
        project_tile::view(self.palette, self.mode, tile)
    }

    fn choices_of_projects(&self) -> Vec<Choice> {
        let Some(control) = self.project_menu() else {
            return Vec::new();
        };
        let all = (control == Control::Filter)
            .then(|| (ALL_PROJECTS.to_owned(), None, Some(Pick::AllProjects)));
        let projects = self.sidebar.projects.iter().map(|entry| {
            let project = &entry.project;
            let id = project.id.clone();
            let problem = self.folder_problem(project);
            let (note, pick) = match (control, problem) {
                (Control::Filter, _) | (_, None) => (problem, Some(Pick::Project(id))),
                (Control::Draft, Some(NO_FOLDER)) => {
                    (Some(CHOOSE_FOLDER), Some(Pick::ChooseFolder(id)))
                }
                (Control::Draft, Some(_)) => (problem, None),
            };
            (project.name.clone(), note, pick)
        });
        let add = (ADD_PROJECT.to_owned(), None, Some(Pick::Add));
        all.into_iter().chain(projects).chain([add]).collect()
    }

    fn pick_project(&mut self, pick: Pick) -> Task<Message> {
        let control = self.projects.menu.take().map(|menu| menu.control);
        match (pick, control) {
            (Pick::Add, _) => self.pick_project_folder(None),
            (Pick::ChooseFolder(project), _) => self.pick_project_folder(Some(project)),
            (Pick::AllProjects, _) => {
                self.projects.filter = None;
                Task::none()
            }
            (Pick::Project(project), Some(Control::Filter)) => {
                self.projects.filter = Some(project);
                self.propose_in_untouched()
            }
            (Pick::Project(project), _) => {
                let select = self.select_project(Some(project));
                Task::batch([operation::focus(crate::FIELD), select])
            }
        }
    }

    /// The filter changed: a new thread nobody touched proposes its project.
    fn propose_in_untouched(&mut self) -> Task<Message> {
        if self.draft().is_none_or(|draft| draft.chosen) || self.has_text() {
            return Task::none();
        }
        self.propose_project().unwrap_or_else(Task::none)
    }

    fn remove_project(&mut self, project: String) -> Task<Message> {
        let Some(core) = self.core.clone() else {
            return Task::none();
        };
        self.projects.storing += 1;
        Task::perform(
            async move {
                let result = match core.delete_project(project.clone()).await {
                    // It is gone already.
                    Err(error) if error.kind != "not_found" => {
                        Err(format!("Could not remove the project: {error}"))
                    }
                    _ => Ok(()),
                };
                Event::Removed { project, result }
            },
            Message::Projects,
        )
    }

    /// Its threads stay, without a project.
    fn forget_project(&mut self, id: &str) {
        self.projects.removed.insert(id.to_owned());
        self.projects.taken.remove(id);
        self.projects.missing.remove(id);
        self.projects.icons.remove(id);
        self.projects.filter.take_if(|filter| filter == id);
        self.selected_project.take_if(|selected| selected == id);
        let projects = &mut self.sidebar.projects;
        if let Some(place) = projects.iter().position(|entry| entry.project.id == id) {
            let entry = projects.remove(place);
            let threads = entry.conversations.into_iter().map(|thread| Conversation {
                project_id: None,
                ..thread
            });
            self.sidebar.unassigned.extend(threads);
        }
        self.place_open_threads();
    }

    /// The threads that are open or kept have the project that the list says.
    pub(crate) fn place_open_threads(&mut self) {
        let projects: HashMap<String, Option<String>> = self
            .sidebar
            .recent_chats()
            .into_iter()
            .map(|thread| (thread.id.clone(), thread.project_id.clone()))
            .collect();
        for chat in self.chat.iter_mut().chain(self.background.values_mut()) {
            if let Some(project) = projects.get(&chat.conversation.id) {
                chat.conversation.project_id.clone_from(project);
            }
        }
    }

    fn close_if_asked(&mut self) -> Task<Message> {
        if self.closing {
            self.request_close()
        } else {
            Task::none()
        }
    }

    /// `Projects` and `Add project…`.
    pub(crate) fn projects_heading(&self) -> Element<'_, Message> {
        let heading = text("Projects").size(12).font(medium());
        let heading = heading.color(self.palette.sidebar_foreground);
        let heading = row![heading, space::horizontal(), self.add_project_button()];
        container(heading.align_y(Center))
            .padding(Padding::ZERO.bottom(6))
            .into()
    }

    /// What the list says without projects.
    pub(crate) fn no_projects_view(&self) -> Element<'_, Message> {
        let p = self.palette;
        let none = row![
            icon(Icon::Folder, 14.0, p.muted_foreground),
            text("No projects yet").size(12)
        ];
        container(none.spacing(8).align_y(Center))
            .padding([6, 2])
            .style(styles::tinted(p.muted_foreground))
            .into()
    }

    /// `Projects`: each one, and `Add project…`.
    pub(crate) fn projects_view(&self, title_chars: usize) -> Element<'_, Message> {
        let p = self.palette;
        let surface = self.sidebar_surface();
        let selected_project = self.selected_project.as_deref();
        let mut projects = column![self.projects_heading()].spacing(2);
        if self.sidebar.projects.is_empty() {
            projects = projects.push(self.no_projects_view());
        }
        for entry in &self.sidebar.projects {
            let project = &entry.project;
            let id = project.id.as_str();
            let selected = selected_project == Some(id);
            let problem = self.folder_problem(project);
            let chars = title_chars.saturating_sub(problem.map_or(0, |problem| problem.len() + 1));
            let name = text(truncate(&project.name, chars))
                .size(12)
                .wrapping(text::Wrapping::None);
            let note = problem.map(|problem| {
                text(problem)
                    .size(11)
                    .wrapping(text::Wrapping::None)
                    .color(surface.text(p.muted_foreground, 0.75))
            });
            let missing = problem == Some(NOT_FOUND);
            let over = give_way::Over::default();
            let content = row![
                self.project_tile(project),
                container(name).width(Fill).clip(true),
                note.map(|note| give_way::end(note, over.clone()))
            ];
            let row = button(content.spacing(8).align_y(Center))
                .width(Fill)
                .padding([6, 8])
                .style(styles::list_item(p, surface, selected))
                .on_press_maybe((!missing).then(|| project_click(id, selected_project)));
            projects = projects.push(self.with_icons(give_way::row(row, over), self.project_actions(project)));
        }
        projects.into()
    }

    /// What can be done with a project, over its row.
    pub(crate) fn project_actions(&self, project: &Project) -> Vec<IconAction> {
        let act = |id, icon, label, event: fn(String) -> Event| {
            (id, icon, label, Message::Projects(event(project.id.clone())))
        };
        let folder = project
            .root_path
            .is_none()
            .then(|| act(CHOOSE_FOLDER_HERE, Icon::FolderOpen, CHOOSE_FOLDER, Event::ChooseFolder));
        folder
            .into_iter()
            .chain([act(REMOVE_HERE, Icon::Close, REMOVE_PROJECT, Event::Remove)])
            .collect()
    }

    pub(crate) fn add_project_button(&self) -> Element<'_, Message> {
        button(text(ADD_PROJECT).size(12))
            .padding([2, 4])
            .style(styles::ghost(self.palette))
            .on_press_maybe(self.core.is_some().then_some(Message::Projects(Event::Add)))
            .into()
    }

    /// The filter of the threads, over them, in `chars` characters; nothing without projects.
    pub(crate) fn filter_view(&self, chars: usize) -> Option<Element<'_, Message>> {
        if self.sidebar.projects.is_empty() {
            return None;
        }
        let p = self.palette;
        let project = self.project_filter().and_then(|id| self.project(id));
        let label = project.map_or(ALL_PROJECTS, |project| &project.name);
        let content = row![
            text(truncate(label, chars.min(20)))
                .size(12)
                .wrapping(text::Wrapping::None),
            icon(Icon::ChevronDown, 12.0, p.muted_foreground),
        ];
        let control = button(content.spacing(4).align_y(Center))
            .padding([2, 4])
            .style(styles::ghost(p))
            .on_press(Message::Projects(Event::Toggle(Control::Filter)));
        Some(self.with_project_menu(Control::Filter, control))
    }

    /// `control` with the projects over it while its menu is open.
    pub(crate) fn with_project_menu<'a>(
        &'a self,
        control: Control,
        view: impl Into<Element<'a, Message>>,
    ) -> Element<'a, Message> {
        let menu = self.projects.menu.as_ref();
        let menu = menu.filter(|menu| menu.control == control);
        let menu = menu.map(|menu| self.project_menu_view(menu));
        popover(view, menu, false, |key| Message::Projects(Event::Key(key)))
    }

    fn project_menu_view(&self, menu: &Menu) -> Element<'_, Message> {
        let p = self.palette;
        let current = match menu.control {
            Control::Filter => &self.projects.filter,
            Control::Draft => &self.selected_project,
        };
        let options = self.choices_of_projects().into_iter().enumerate();
        let options = options.map(|(index, (label, note, pick))| {
            let used = match &pick {
                Some(Pick::AllProjects) => current.is_none(),
                Some(Pick::Project(id)) => current.as_ref() == Some(id),
                _ => false,
            };
            let quiet = pick.is_none() || pick == Some(Pick::Add);
            let name = text(truncate(&label, NAME_CHARS))
                .size(13)
                .wrapping(text::Wrapping::None)
                .color_maybe(quiet.then_some(p.muted_foreground));
            let note = note.map(|note| text(note).size(11).color(p.muted_foreground));
            let check = used.then(|| icon(Icon::Check, 14.0, p.foreground));
            // After `All projects`, if it is there.
            let place = index.checked_sub(usize::from(menu.control == Control::Filter));
            let project = place.and_then(|place| self.sidebar.projects.get(place));
            let tile = project.map(|entry| self.project_tile(&entry.project));
            let content = row![tile, name, space::horizontal(), note, check];
            button(content.spacing(8).align_y(Center).height(Fill))
                .width(Fill)
                .height(ITEM)
                .padding([0, 8])
                .style(styles::menu_item(p, index == menu.marked))
                .on_press_maybe(pick.map(|pick| Message::Projects(Event::Pick(pick))))
                .into()
        });
        let options = scrollable(column(options)).style(styles::scrollbar(p));
        container(container(options).max_height(SEEN))
            .id("menu")
            .width(300)
            .padding(4)
            .style(styles::menu(p))
            .into()
    }

    /// The question before removing a project, while it is asked.
    pub(crate) fn removal_view(&self) -> Option<Element<'_, Message>> {
        let p = self.palette;
        let body = self.removal_question()?;
        let choice = |label, event| {
            button(text(label).size(13))
                .padding([6, 14])
                .on_press(Message::Projects(event))
        };
        let buttons = row![
            space::horizontal(),
            choice(CANCEL, Event::CancelRemove).style(styles::outline(p)),
            choice(REMOVE, Event::ConfirmRemove).style(styles::danger(p)),
        ]
        .spacing(8);
        let title = REMOVE_PROJECT.to_owned();
        Some(paste_dialog::card(p, title, body, buttons.into()))
    }
}

fn take_error(folder: &Path, error: &AppError) -> String {
    if error.kind == NOT_A_REPOSITORY {
        return not_a_repository(folder);
    }
    format!("Could not add the project: {error}")
}

/// Looks for the folders of `projects`, their id and root, and says which are not there when that
/// changes. The disk is not looked at in the window's thread.
pub fn missing_folders(projects: &[(String, String)]) -> impl Stream<Item = Message> + use<> {
    let projects = projects.to_vec();
    let look = move || {
        let projects = projects.clone();
        async move {
            let gone = projects
                .into_iter()
                .filter(|(_, root)| !Path::new(root).is_dir());
            let look = move || gone.map(|(id, _)| id).collect::<Vec<_>>();
            off_thread(look).await.unwrap_or_default()
        }
    };
    watch(look, |missing| Message::Projects(Event::Missing(missing)))
}
