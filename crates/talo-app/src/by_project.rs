//! The threads by project and worktree (HU #7): what git has in each project that is unfolded, looked
//! at while the window can be seen, and the tree that the sidebar draws with it. Where a thread goes and
//! what a folded place says are talo-core's rules (`worktrees`, `services::thread_state`).

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use iced::advanced::graphics::text::Paragraph;
use iced::advanced::text::Paragraph as _;
use iced::futures::{SinkExt, Stream};
use iced::widget::{Column, button, column, container, hover, row, stack, text, tooltip};
use iced::{Center, Element, Fill, Padding, Task};
use talo_core::models::{Conversation, Project};
use talo_core::services::thread_state::{self, Activity, State};
use talo_core::worktrees::{self, Head, Worktree};

use crate::icons::{Icon, icon};
use crate::projects::NOT_FOUND;
use crate::ring::{self, Ring};
use crate::sidebar::{
    NO_REPOSITORY, NO_THREADS, SIDE, STATE_GAP, ThreadRow, state_mark, state_view,
};
use crate::{
    App, DraftRepository, Message, occlusion, off_thread, repository_label, semibold, styles,
    truncate,
};

/// The control that changes between the threads by project and by section.
pub const BY_PROJECT: &str = "By project";
/// The threads without one.
pub const NO_PROJECT: &str = "No project";
/// What a worktree without any says.
pub const NONE_HERE: &str = "No threads";
/// The threads of a project whose folder is in none of its worktrees.
pub const OTHER_FOLDERS: &str = "Other folders";
/// Starts a thread in a worktree.
pub const NEW_THREAD_HERE: &str = "New thread here";
/// Where a new thread works: in the folder as it is, not in a worktree of its own.
pub const CURRENT_CHECKOUT: &str = "Current checkout";
/// Over a worktree, when git does not say what changed.
pub const NO_CHANGES_READ: &str = "Could not read changes";
/// Over a project, when git does not list its worktrees.
pub const NO_WORKTREES_READ: &str = "Could not read worktrees";

/// How long passes from one look to the next.
const LOOK: Duration = Duration::from_secs(2);

/// How much each level is to the right of the one above, and the characters that takes.
const INDENT: f32 = 10.0;
const INDENT_CHARS: usize = 2;

/// Over each project but the first.
const BETWEEN: f32 = 10.0;

/// The side of the `+` of a project, and how far it is from the heading.
const PLUS: f32 = 22.0;
const PLUS_GAP: f32 = 2.0;

/// Between the parts of a heading, and at its sides.
const GAP: f32 = 6.0;
/// The side of its icons.
const ICON: f32 = 12.0;
/// The most characters of a name that a heading may have.
const LONGEST: usize = 200;

/// Something that folds.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Node {
    Project(String),
    Worktree(PathBuf),
    /// Threads of a project that are in no worktree, by the name of their group.
    Group(String, &'static str),
    NoProject,
    /// The settled threads of a place.
    Settled(Box<Node>),
}

/// What git said of the folder of each thread: where it is without links, or `None` if it is gone.
type Folders = HashMap<String, Option<PathBuf>>;

#[derive(Debug, Clone)]
pub enum Event {
    /// `By project`: the threads by project, or by section.
    ToggleView,
    /// A heading: fold or unfold it.
    Fold(Node),
    /// What git lists in a project.
    Listed {
        project: String,
        result: Result<Vec<Worktree>, String>,
    },
    /// How many files changed in a worktree; `None`: git did not say.
    Changed {
        path: PathBuf,
        files: Option<usize>,
    },
    Folders(Folders),
    /// `New thread here`, in a worktree of a project, or its `+`, in its main checkout.
    NewThread {
        project: String,
        worktree: PathBuf,
    },
    /// Whether any part of the window can be seen.
    Visible(bool),
    /// Whether the system asks for less motion.
    LessMotion(bool),
}

#[derive(Debug, Default)]
struct Listing {
    /// The last ones that git listed.
    worktrees: Vec<Worktree>,
    failed: bool,
}

#[derive(Debug, Default)]
pub(crate) struct ByProject {
    /// What is not as at first: folded, or unfolded if it is a `Settled`.
    turned: HashSet<Node>,
    listings: HashMap<String, Listing>,
    changes: HashMap<PathBuf, Option<usize>>,
    folders: Folders,
    out_of_sight: bool,
    less_motion: bool,
}

impl ByProject {
    fn is_folded(&self, node: &Node) -> bool {
        self.turned.contains(node) != matches!(node, Node::Settled(_))
    }
}

/// The threads of a place: of a worktree, or of a project that has none to show.
#[derive(Debug, Clone)]
pub struct Group<'a> {
    /// `None`: they go right under the project.
    pub heading: Option<Heading>,
    pub node: Node,
    pub folded: bool,
    /// The pinned ones first.
    pub threads: Vec<ThreadRow<'a>>,
    pub settled: Vec<ThreadRow<'a>>,
    pub settled_folded: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Heading {
    /// The branch of a worktree, `HEAD detached @ abc1234`, or what these threads have in common.
    pub name: String,
    pub worktree: Option<PathBuf>,
    /// How many files changed in it, if any did.
    pub changes: Option<usize>,
    /// Git did not say what changed.
    pub unread: bool,
}

/// A project, or the threads without one.
#[derive(Debug, Clone)]
pub struct Branch<'a> {
    pub project: Option<&'a Project>,
    pub node: Node,
    pub folded: bool,
    pub groups: Vec<Group<'a>>,
}

impl Heading {
    /// What it says with the pointer over it: where the worktree is, and whether its changes could not
    /// be read.
    pub fn hint(&self) -> Option<String> {
        let path = repository_label(&self.worktree.as_ref()?.to_string_lossy(), None);
        Some(match self.unread {
            true => format!("{path}\n{NO_CHANGES_READ}"),
            false => path,
        })
    }
}

impl Group<'_> {
    /// How many threads it has, without the settled ones.
    pub fn count(&self) -> usize {
        self.threads.len()
    }

    /// The most urgent state in it and what it says, if it says more than a time.
    pub fn urgent(&self) -> Option<(State, &str)> {
        most_urgent(&self.threads)
    }
}

impl Branch<'_> {
    pub fn count(&self) -> usize {
        self.groups.iter().map(Group::count).sum()
    }

    pub fn urgent(&self) -> Option<(State, &str)> {
        most_urgent(self.groups.iter().flat_map(|group| &group.threads))
    }
}

fn most_urgent<'a, 'b: 'a>(
    threads: impl IntoIterator<Item = &'a ThreadRow<'b>>,
) -> Option<(State, &'a str)> {
    let threads = threads
        .into_iter()
        .map(|row| (row.state, row.label.as_str()));
    threads
        .min_by_key(|(state, _)| *state)
        .filter(|(state, _)| *state != State::Idle)
}

/// What a worktree is called: its branch or its commit.
pub fn head_label(head: &Head) -> String {
    match head {
        Head::Branch(branch) => branch.clone(),
        Head::Detached(commit) => format!("HEAD detached @ {commit}"),
    }
}

/// The id of the `+` of a project.
pub fn plus_id(project: &str) -> String {
    format!("new-thread-{project}")
}

/// `New thread in api`, over the `+` of a project.
pub fn new_thread_in(project: &str) -> String {
    format!("New thread in {project}")
}

/// Whether the system asks for less motion, now.
pub(crate) fn ask_motion(window: iced::window::Id) -> Task<Message> {
    let asked = iced::window::run(window, |_| occlusion::less_motion());
    asked.map(|less| Message::ByProject(Event::LessMotion(less)))
}

impl App {
    /// The ring of a project of the tree: that its folder is gone goes before what its threads do.
    pub fn project_ring(&self, branch: &Branch<'_>) -> Ring {
        let gone = branch
            .project
            .and_then(|project| self.folder_problem(project));
        match branch.urgent() {
            _ if gone == Some(NOT_FOUND) => Ring::Gone,
            Some((state, _)) => Ring::State(state),
            None => Ring::Empty,
        }
    }

    /// What the heading of a project says with the pointer over it: where it is and what goes on.
    pub fn project_hint(&self, branch: &Branch<'_>) -> Option<String> {
        let project = branch.project?;
        let path = project.root_path.as_deref();
        let path = path.map(|path| repository_label(path, None));
        let listing = self.tree.listings.get(&project.id);
        let problem = self.folder_problem(project);
        // Without its folder there is nothing to read.
        let unread = problem.is_none() && listing.is_some_and(|listing| listing.failed);
        let lines = [
            path,
            unread.then(|| NO_WORKTREES_READ.to_owned()),
            branch.urgent().map(|(_, label)| label.to_owned()),
            problem.map(str::to_owned),
        ];
        let lines: Vec<String> = lines.into_iter().flatten().collect();
        (!lines.is_empty()).then(|| lines.join("\n"))
    }

    /// Its circle in its ring.
    fn ringed(&self, project: &Project, ring: Ring) -> Element<'_, Message> {
        let p = self.palette;
        let color = match ring {
            Ring::State(state) => state_mark(p, state).map(|(_, color)| color),
            _ => None,
        };
        let color = color.unwrap_or(self.sidebar_surface().text(p.muted_foreground, 0.75));
        let moves = !self.tree.out_of_sight && !self.tree.less_motion;
        let circle = container(self.project_tile(project)).center(ring::SIZE);
        stack![circle, ring::view(ring, color, moves)].into()
    }

    /// Whether the sidebar shows the threads by project, or by section.
    pub fn by_project(&self) -> bool {
        self.chat_background.by_project
    }

    /// The projects as the sidebar lists them, then the threads without one.
    pub fn tree(&self) -> Vec<Branch<'_>> {
        let filter = self.project_filter();
        let shown = |id: &str| filter.is_none_or(|filter| filter == id);
        let projects = self.sidebar.projects.iter();
        let projects = projects
            .filter(|entry| shown(&entry.project.id))
            .map(|entry| {
                let node = Node::Project(entry.project.id.clone());
                Branch {
                    project: Some(&entry.project),
                    folded: self.tree.is_folded(&node),
                    groups: self.project_groups(&entry.project, &entry.conversations),
                    node,
                }
            });
        let loose = &self.sidebar.unassigned;
        let loose = (filter.is_none() && !loose.is_empty()).then(|| Branch {
            project: None,
            node: Node::NoProject,
            folded: self.tree.is_folded(&Node::NoProject),
            groups: vec![self.group(None, Node::NoProject, loose.iter().collect())],
        });
        projects.chain(loose).collect()
    }

    /// The threads of `project` by worktree. All together until git lists them.
    fn project_groups<'a>(
        &'a self,
        project: &Project,
        threads: &'a [Conversation],
    ) -> Vec<Group<'a>> {
        let id = &project.id;
        let listing = self
            .tree
            .listings
            .get(id)
            .filter(|listing| !listing.worktrees.is_empty());
        let Some(listing) = listing.filter(|_| self.folder_problem(project).is_none()) else {
            return vec![self.group(None, Node::Project(id.clone()), threads.iter().collect())];
        };
        // Git goes on listing the ones deleted by hand.
        let worktrees: Vec<_> = listing.worktrees.iter().filter(|it| it.exists).collect();
        let mut here = vec![Vec::new(); worktrees.len()];
        let mut elsewhere = [NOT_FOUND, OTHER_FOLDERS, NO_REPOSITORY].map(|name| (name, vec![]));
        for thread in threads {
            let folder = thread.repository_path.as_ref();
            let known = folder.and_then(|folder| self.tree.folders.get(folder));
            let place = match (folder, known) {
                (None, _) => Err(2),
                (_, Some(None)) => Err(0),
                (Some(folder), known) => {
                    let folder = known
                        .and_then(Option::as_deref)
                        .unwrap_or(Path::new(folder));
                    let paths = worktrees.iter().map(|worktree| worktree.path.as_path());
                    worktrees::innermost(folder, paths).ok_or(1)
                }
            };
            match place {
                Ok(worktree) => here[worktree].push(thread),
                Err(group) => elsewhere[group].1.push(thread),
            }
        }
        let worktrees = worktrees.into_iter().zip(here).map(|(worktree, threads)| {
            let files = self.tree.changes.get(&worktree.path).copied();
            let heading = Heading {
                name: head_label(&worktree.head),
                worktree: Some(worktree.path.clone()),
                changes: files.flatten().filter(|files| *files > 0),
                unread: files == Some(None),
            };
            self.group(
                Some(heading),
                Node::Worktree(worktree.path.clone()),
                threads,
            )
        });
        let elsewhere = elsewhere
            .into_iter()
            .filter(|(_, threads)| !threads.is_empty());
        let elsewhere = elsewhere.map(|(name, threads)| {
            let heading = Heading {
                name: name.to_owned(),
                worktree: None,
                changes: None,
                unread: false,
            };
            self.group(Some(heading), Node::Group(id.clone(), name), threads)
        });
        worktrees.chain(elsewhere).collect()
    }

    fn group<'a>(
        &'a self,
        heading: Option<Heading>,
        node: Node,
        threads: Vec<&'a Conversation>,
    ) -> Group<'a> {
        let threads = threads
            .into_iter()
            .map(|thread| (thread, self.thread_activity(thread)));
        let (threads, settled) = thread_state::together(threads);
        let rows = |threads: Vec<(&'a Conversation, Activity)>| {
            let row = |(thread, activity)| self.thread_row(thread, &activity);
            threads.into_iter().map(row).collect()
        };
        Group {
            folded: heading.is_some() && self.tree.is_folded(&node),
            heading,
            threads: rows(threads),
            settled: rows(settled),
            settled_folded: self.tree.is_folded(&Node::Settled(Box::new(node.clone()))),
            node,
        }
    }

    /// The unfolded projects of the tree whose folder is there, if the tree can be seen.
    fn unfolded(&self) -> impl Iterator<Item = &crate::ProjectEntry> {
        let seen = self.by_project()
            && self.core.is_some()
            && self.chat_background.sidebar_visible
            && !self.tree.out_of_sight;
        let entries = self.sidebar.projects.iter().filter(move |_| seen);
        entries.filter(|entry| {
            let project = &entry.project;
            self.folder_problem(project).is_none()
                && self
                    .project_filter()
                    .is_none_or(|filter| filter == project.id)
                && !self.tree.is_folded(&Node::Project(project.id.clone()))
        })
    }

    /// The projects whose worktrees are listed now, their id and root, for [`listed`].
    pub fn listed_projects(&self) -> Vec<(String, String)> {
        let project = |entry: &crate::ProjectEntry| {
            Some((entry.project.id.clone(), entry.project.root_path.clone()?))
        };
        self.unfolded().filter_map(project).collect()
    }

    /// The worktrees whose changes are counted now, for [`changed`].
    pub fn counted_worktrees(&self) -> Vec<PathBuf> {
        let listing = |entry: &crate::ProjectEntry| self.tree.listings.get(&entry.project.id);
        let worktrees = self
            .unfolded()
            .filter_map(listing)
            .flat_map(|it| &it.worktrees);
        let there = worktrees.filter(|worktree| worktree.exists);
        there.map(|worktree| worktree.path.clone()).collect()
    }

    /// The folders of the threads that are being placed, for [`folders`].
    pub fn thread_folders(&self) -> Vec<String> {
        let threads = self.unfolded().flat_map(|entry| &entry.conversations);
        let mut folders: Vec<_> = threads
            .filter_map(|thread| thread.repository_path.clone())
            .collect();
        folders.sort_unstable();
        folders.dedup();
        folders
    }

    pub(crate) fn tree_event(&mut self, event: Event) -> Task<Message> {
        match event {
            Event::ToggleView => {
                return self.change_background(|preference| {
                    preference.by_project = !preference.by_project;
                });
            }
            Event::Fold(node) => {
                if !self.tree.turned.remove(&node) {
                    self.tree.turned.insert(node);
                }
            }
            Event::Listed { project, result } => {
                let listing = self.tree.listings.entry(project).or_default();
                listing.failed = result.is_err();
                if let Ok(worktrees) = result {
                    listing.worktrees = worktrees;
                }
            }
            Event::Changed { path, files } => {
                self.tree.changes.insert(path, files);
            }
            // The ones of a project folded meanwhile are kept.
            Event::Folders(folders) => self.tree.folders.extend(folders),
            Event::NewThread { project, worktree } => {
                return self.new_thread_in(project, &worktree);
            }
            Event::Visible(visible) => self.tree.out_of_sight = !visible,
            Event::LessMotion(less) => self.tree.less_motion = less,
        }
        Task::none()
    }

    /// The draft, with its text, in a worktree of `project` as it is now.
    fn new_thread_in(&mut self, project: String, worktree: &Path) -> Task<Message> {
        if self.core.is_none() || self.has_dialog() {
            return Task::none();
        }
        // What it would propose is not wanted.
        let _ = self.open_draft();
        let listed = self.tree.listings.get(&project);
        let mut listed = listed.into_iter().flat_map(|listing| &listing.worktrees);
        let branch = listed
            .find(|it| it.path == worktree)
            .and_then(|it| match &it.head {
                Head::Branch(branch) => Some(branch.clone()),
                Head::Detached(_) => None,
            });
        let path = worktree.to_string_lossy().into_owned();
        if let Some(draft) = &mut self.draft {
            draft.repository = Some(DraftRepository {
                path: path.clone(),
                branch: branch.unwrap_or_default(),
            });
        }
        self.selected_project = Some(project);
        Task::batch([
            iced::widget::operation::focus(crate::FIELD),
            self.propose(path, true),
        ])
    }

    /// Whether any project can have a new thread from its heading.
    pub(crate) fn has_plus(&self) -> bool {
        let mut projects = self.sidebar.projects.iter();
        projects.any(|entry| self.plus(&entry.project).is_some())
    }

    /// What the `+` of a project does; `None` without a folder to start in.
    fn plus(&self, project: &Project) -> Option<Message> {
        if self.folder_problem(project).is_some() {
            return None;
        }
        let worktree = PathBuf::from(project.root_path.as_ref()?);
        let project = project.id.clone();
        Some(Message::ByProject(Event::NewThread { project, worktree }))
    }

    /// The `+` at the end of the heading of a project, quiet until the pointer is on it.
    fn plus_view(&self, project: &Project) -> Option<Element<'_, Message>> {
        let press = self.plus(project)?;
        let p = self.palette;
        let surface = self.sidebar_surface();
        let plus = |color| container(icon(Icon::Plus, 14.0, color)).center(Fill);
        let quiet = plus(surface.text(p.muted_foreground, 0.75));
        let button = button(hover(quiet, plus(p.sidebar_foreground)))
            .width(PLUS)
            .height(PLUS)
            .padding(0)
            .style(styles::list_item(p, surface, false))
            .on_press(press);
        let button = container(button).id(plus_id(&project.id));
        Some(self.hinted(button, new_thread_in(&project.name)))
    }

    /// `view`, and `hint` with the pointer over it.
    fn hinted<'a>(
        &self,
        view: impl Into<Element<'a, Message>>,
        hint: String,
    ) -> Element<'a, Message> {
        let hint = container(text(hint).size(12)).padding([6, 10]);
        let hint = hint.style(styles::settings_card(self.palette));
        tooltip(view, hint, tooltip::Position::Right).gap(8).into()
    }

    /// `By project`, marked while they are.
    pub(crate) fn view_toggle(&self) -> Element<'_, Message> {
        button(text(BY_PROJECT).size(12).wrapping(text::Wrapping::None))
            .padding([2, 6])
            .style(styles::list_item(
                self.palette,
                self.sidebar_surface(),
                self.by_project(),
            ))
            .on_press(Message::ByProject(Event::ToggleView))
            .into()
    }

    /// The tree, its titles cut to `title_chars`.
    pub(crate) fn tree_view(&self, title_chars: usize) -> Element<'_, Message> {
        let p = self.palette;
        let mut tree = Column::new().spacing(2);
        if self.sidebar.projects.is_empty() {
            tree = tree.push(self.no_projects_view());
        }
        let branches = self.tree();
        if self.sidebar.projects.is_empty() && branches.is_empty() && self.threads_loaded() {
            let none = text(NO_THREADS).size(12).color(p.muted_foreground);
            tree = tree.push(container(none).padding([6, 8]));
        }
        for (index, branch) in branches.into_iter().enumerate() {
            let apart = if index > 0 { BETWEEN } else { 0.0 };
            let branch = self.branch_view(branch, title_chars);
            tree = tree.push(container(branch).padding(Padding::ZERO.top(apart)));
        }
        tree.into()
    }

    fn branch_view<'a>(&'a self, branch: Branch<'a>, chars: usize) -> Element<'a, Message> {
        let project = branch.project;
        let hint = self.project_hint(&branch);
        let ring = self.project_ring(&branch);
        let heading = self.heading_view(Line {
            name: project.map_or(NO_PROJECT, |project| &project.name),
            project: project.map(|project| (project, ring)),
            note: project.and_then(|project| self.folder_problem(project)),
            changes: None,
            count: Some(branch.count()),
            // The ring says it with a color, and that is not enough.
            urgent: branch
                .urgent()
                .filter(|_| branch.folded || project.is_some()),
            folded: branch.folded,
            hint,
            node: branch.node.clone(),
            actions: project
                .map(|project| self.project_actions(project))
                .unwrap_or_default(),
            chars,
        });
        let mut view = column![heading].spacing(2);
        if !branch.folded {
            let id = project.map(|project| project.id.as_str());
            for group in branch.groups {
                view = view.push(self.group_view(id, group, chars));
            }
        }
        view.into()
    }

    fn group_view<'a>(
        &'a self,
        project: Option<&str>,
        group: Group<'a>,
        chars: usize,
    ) -> Element<'a, Message> {
        let chars = chars.saturating_sub(INDENT_CHARS);
        let mut view = Column::new().spacing(2);
        if let Some(heading) = &group.heading {
            let new_thread = || {
                let event = Event::NewThread {
                    project: project?.to_owned(),
                    worktree: heading.worktree.clone()?,
                };
                Some((NEW_THREAD_HERE, Message::ByProject(event)))
            };
            let hint = heading.hint();
            view = view.push(self.heading_view(Line {
                name: &heading.name,
                project: None,
                note: None,
                changes: heading.changes,
                count: group.folded.then_some(group.count()),
                urgent: group.urgent().filter(|_| group.folded),
                folded: group.folded,
                hint,
                node: group.node.clone(),
                actions: new_thread().into_iter().collect(),
                chars,
            }));
        }
        if !group.folded {
            let inner = if group.heading.is_some() { INDENT } else { 0.0 };
            let chars = chars.saturating_sub(if inner > 0.0 { INDENT_CHARS } else { 0 });
            view = view.push(
                container(self.group_threads(group, chars)).padding(Padding::ZERO.left(inner)),
            );
        }
        container(view).padding(Padding::ZERO.left(INDENT)).into()
    }

    fn group_threads<'a>(&'a self, group: Group<'a>, chars: usize) -> Element<'a, Message> {
        let p = self.palette;
        let mut view = Column::new().spacing(2);
        if group.threads.is_empty() && group.settled.is_empty() {
            let none = text(NONE_HERE).size(12);
            let none = none.color(self.sidebar_surface().text(p.muted_foreground, 0.75));
            view = view.push(container(none).padding([4, 8]));
        }
        for thread in group.threads {
            view = view.push(self.thread_view(thread, chars));
        }
        if !group.settled.is_empty() {
            view = view.push(self.heading_view(Line {
                name: &format!("Settled {}", group.settled.len()),
                project: None,
                note: None,
                changes: None,
                count: None,
                urgent: None,
                folded: group.settled_folded,
                hint: None,
                node: Node::Settled(Box::new(group.node)),
                actions: Vec::new(),
                chars,
            }));
            if !group.settled_folded {
                for thread in group.settled {
                    view = view.push(self.settled_view(thread, chars));
                }
            }
        }
        view.into()
    }

    /// The line of something that folds: a click on it folds or unfolds it.
    fn heading_view(&self, line: Line<'_>) -> Element<'_, Message> {
        let p = self.palette;
        let surface = self.sidebar_surface();
        let quiet = surface.text(p.muted_foreground, 0.75);
        let small = |label: String| {
            let label = text(label).size(11).font(iced::Font::DEFAULT);
            label.wrapping(text::Wrapping::None)
        };
        let changes = line.changes.map(|files| format!("● {files}"));
        let count = line.count.map(|count| count.to_string());
        let plus = line
            .project
            .and_then(|(project, _)| self.plus_view(project));
        let (name, words) = if line.project.is_some() {
            let after = [count.as_deref()].into_iter().flatten();
            self.project_name(&line, after, plus.is_some())
        } else {
            let label = line.urgent.map(|(_, label)| label);
            let after = [line.note, changes.as_deref(), count.as_deref(), label];
            let after = after.into_iter().flatten().map(|it| it.chars().count() + 1);
            // An icon takes the place of two characters.
            let icon = if label.is_some() { 2 } else { 0 };
            let after = after.sum::<usize>() + icon;
            let chars = line.chars.saturating_sub(after).max(4);
            (truncate(line.name, chars), true)
        };
        let name = text(name).wrapping(text::Wrapping::None);
        let gone = line.note == Some(NOT_FOUND);
        let name = match line.project {
            Some(_) if gone => name.size(13).font(semibold()),
            Some(_) => {
                let name = name.size(13).font(semibold());
                name.color(p.sidebar_foreground)
            }
            None => name.size(12),
        };
        let arrow = if line.folded {
            Icon::ChevronRight
        } else {
            Icon::ChevronDown
        };
        let state = line.urgent.map(|(state, label)| {
            let shown = if words { label } else { "" };
            let view = container(state_view(p, surface, state, shown.to_owned()));
            // As wide in all the seconds, so that what is before stays.
            match line.project {
                Some(_) if words => view.width(state_width(state, label)),
                _ => view,
            }
        });
        let note = line.note.map(|note| match words {
            true => Element::from(small(note.to_owned()).color(quiet)),
            false => icon(Icon::Approval, ICON, quiet),
        });
        let content = row![
            icon(arrow, ICON, p.muted_foreground),
            line.project
                .map(|(project, ring)| self.ringed(project, ring)),
            container(name).width(Fill).clip(true),
            note,
            changes.map(|changes| small(changes).color(p.approval)),
            count.map(|count| small(count).color(quiet)),
            state,
        ];
        let heading = button(content.spacing(GAP).align_y(Center))
            .width(Fill)
            .padding([if line.project.is_some() { 3.0 } else { 5.0 }, GAP])
            .style(styles::list_item(p, surface, false))
            .on_press(Message::ByProject(Event::Fold(line.node)));
        let heading: Element<'_, Message> = match line.hint {
            Some(hint) => self.hinted(heading, hint),
            None => heading.into(),
        };
        let heading = if line.actions.is_empty() {
            heading
        } else {
            self.with_actions(heading, line.actions)
        };
        // Beside it, so it is there also under the actions, and does not fold it.
        match plus {
            Some(plus) => row![container(heading).width(Fill), plus]
                .spacing(PLUS_GAP)
                .align_y(Center)
                .into(),
            None => heading,
        }
    }

    /// The name of a project, whole if it fits in its line, and whether its state and what is wrong with
    /// its folder are there with words: the name goes before them, and the tooltip has them too.
    fn project_name<'a>(
        &self,
        line: &Line<'_>,
        after: impl Iterator<Item = &'a str>,
        plus: bool,
    ) -> (String, bool) {
        let width = self
            .sidebar_width()
            .unwrap_or(f32::from(crate::background::SIDEBAR_MIN));
        let mut room = width - 2.0 * SIDE - 2.0 * GAP - (ICON + GAP) - (ring::SIZE + GAP);
        if plus {
            room -= PLUS + PLUS_GAP;
        }
        room -= after.map(|text| GAP + small_width(text)).sum::<f32>();
        let state = line
            .urgent
            .map_or(0.0, |(state, label)| GAP + state_width(state, label));
        let note = line.note.map_or(0.0, |note| GAP + small_width(note));
        let name = |name: &str| text_width(name, 13.0, semibold());
        let whole = name(line.name);
        if whole <= room - state - note {
            return (line.name.to_owned(), true);
        }
        let icons = line.urgent.is_some() as u8 + line.note.is_some() as u8;
        // An icon with no words after it.
        let state = if line.urgent.is_some() {
            STATE_GAP
        } else {
            0.0
        };
        let room = room - f32::from(icons) * (GAP + ICON) - state;
        if whole <= room {
            return (line.name.to_owned(), false);
        }
        // The most characters that fit.
        let (mut fits, mut over) = (1, line.name.chars().count().min(LONGEST));
        while fits + 1 < over {
            let half = usize::midpoint(fits, over);
            if name(&truncate(line.name, half)) <= room {
                fits = half;
            } else {
                over = half;
            }
        }
        (truncate(line.name, fits), false)
    }
}

/// How wide `content` is in one line.
fn text_width(content: &str, size: f32, font: iced::Font) -> f32 {
    let text = iced::advanced::Text {
        content,
        bounds: iced::Size::INFINITE,
        size: size.into(),
        line_height: text::LineHeight::default(),
        font,
        align_x: text::Alignment::Default,
        align_y: iced::alignment::Vertical::Top,
        shaping: text::Shaping::default(),
        wrapping: text::Wrapping::None,
    };
    // Up, as it is laid out.
    Paragraph::with_text(text).min_width().ceil()
}

fn small_width(content: &str) -> f32 {
    text_width(content, 11.0, iced::Font::DEFAULT)
}

/// What a state takes with its words: at work, as much as with any seconds or minutes.
fn state_width(state: State, label: &str) -> f32 {
    let mut words = small_width(label);
    if state == State::Working {
        words = words.max(small_width("Working 00m"));
    }
    ICON + STATE_GAP + words
}

/// What [`App::heading_view`] draws.
struct Line<'a> {
    name: &'a str,
    /// The one it is the heading of, and its ring.
    project: Option<(&'a Project, Ring)>,
    note: Option<&'static str>,
    changes: Option<usize>,
    count: Option<usize>,
    urgent: Option<(State, &'a str)>,
    folded: bool,
    /// What it says with the pointer over it.
    hint: Option<String>,
    node: Node,
    actions: Vec<(&'static str, Message)>,
    chars: usize,
}

/// Asks `look` again and again and tells what changed, so nothing is drawn while all is the same. The
/// next look waits for the one before to end, and as long as it took.
pub(crate) fn watch<T, L>(
    look: impl Fn() -> L + Send + 'static,
    tell: impl Fn(T) -> Message + Send + 'static,
) -> impl Stream<Item = Message>
where
    T: Clone + PartialEq + Send + 'static,
    L: Future<Output = T> + Send,
{
    iced::stream::channel(1, async move |mut output| {
        let mut told = None;
        loop {
            let start = Instant::now();
            let seen = look().await;
            let took = start.elapsed();
            if told.as_ref() != Some(&seen) {
                told = Some(seen.clone());
                if output.send(tell(seen)).await.is_err() {
                    return;
                }
            }
            worktrees::pause(LOOK.max(took)).await;
        }
    })
}

/// The worktrees that git lists in a project, its id and root, whenever they change.
pub fn listed((project, root): &(String, String)) -> impl Stream<Item = Message> + use<> {
    let (project, root) = (project.clone(), PathBuf::from(root));
    let look = move || {
        let root = root.clone();
        async move {
            worktrees::look(&root)
                .await
                .map_err(|error| error.to_string())
        }
    };
    watch(look, move |result| {
        let project = project.clone();
        Message::ByProject(Event::Listed { project, result })
    })
}

/// How many files changed in the worktree `path`, whenever that changes.
pub fn changed(path: &Path) -> impl Stream<Item = Message> + use<> {
    let path = path.to_owned();
    let folder = path.clone();
    let look = move || {
        let folder = folder.clone();
        async move { worktrees::changes(&folder).await.ok() }
    };
    watch(look, move |files| {
        let path = path.clone();
        Message::ByProject(Event::Changed { path, files })
    })
}

/// Where the folders of the threads are, whenever that changes.
pub fn folders(paths: &[String]) -> impl Stream<Item = Message> + use<> {
    let paths = paths.to_vec();
    let look = move || {
        let paths = paths.clone();
        let look = off_thread(move || {
            let place = |path: String| {
                let folder = Path::new(&path);
                let real = folder.is_dir().then(|| worktrees::resolved(folder));
                (path, real)
            };
            paths.into_iter().map(place).collect::<Folders>()
        });
        async move { look.await.unwrap_or_default() }
    };
    watch(look, |folders| Message::ByProject(Event::Folders(folders)))
}
