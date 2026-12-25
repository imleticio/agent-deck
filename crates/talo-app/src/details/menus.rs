//! What the rows of the card open: the checkouts, the editors and the branches.

use std::path::PathBuf;

use iced::widget::{button, column, container, operation, row, scrollable, text, text_input};
use iced::{Center, Element, Fill, Task};
use talo_core::git::{self, git_new_branch, git_switch_branch};
use talo_core::worktrees::Head;

use super::reveal::{Look, reveal};
use super::{AGENT_WORKING, AROUND, Event, LOADING, Repository, Under, WIDTH};
use crate::by_project::{self, head_label};
use crate::icons::{Icon, icon};
use crate::popover::Key;
use crate::projects::CHOOSE_FOLDER;
use crate::{App, DraftRepository, Message, folder_name, styles, truncate};

/// The ids of the search field and of the options.
pub const SEARCH: &str = "details-search";
const OPTIONS: &str = "details-options";

pub const SEARCH_BRANCHES: &str = "Search branches";
pub const NO_BRANCHES: &str = "No branches found";
/// A branch that is checked out in another one cannot be in this one.
pub const IN_ANOTHER: &str = "In another worktree";
/// Under the checkouts of a thread that has its folder already.
pub const OPENS_ANOTHER: &str = "Another one opens a new thread there.";

const ITEM: f32 = 32.0;
/// How much of a long list is seen.
const SEEN: f32 = 9.0 * ITEM;
/// The branches that are listed at once; the rest are searched.
const MOST: usize = 100;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Menu {
    Checkouts,
    Editors,
    Branches,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Pick {
    Checkout(PathBuf),
    /// The folder picker, in a new thread.
    OtherFolder,
    Editor(&'static str),
    Branch(String),
    /// One that is only in origin.
    OriginBranch(String),
    NewBranch(String),
}

#[derive(Debug)]
pub(super) struct Open {
    pub(super) kind: Menu,
    query: String,
    /// The option that Enter chooses.
    marked: usize,
    /// The keys marked it: a list that is read again leaves it.
    moved: bool,
}

/// An option: `pick` is `None` if it cannot be chosen.
struct Choice {
    label: String,
    note: Option<String>,
    used: bool,
    pick: Option<Pick>,
}

/// `Create branch "fix-login"`.
pub fn create_branch(name: &str) -> String {
    format!("Create branch \"{name}\"")
}

impl App {
    /// The open menu of the card.
    pub fn details_menu(&self) -> Option<Menu> {
        self.details.menu.as_ref().map(|open| open.kind)
    }

    /// Its options, as shown.
    pub fn details_options(&self) -> Vec<String> {
        let line = |choice: Choice| match choice.note {
            Some(note) => format!("{} | {note}", choice.label),
            None => choice.label,
        };
        self.detail_choices().into_iter().map(line).collect()
    }

    /// `over_field`: the one of the row over the message field.
    pub(super) fn toggle_menu(&mut self, kind: Menu, over_field: bool) -> Task<Message> {
        let open = self.details.menu.take();
        let there = std::mem::replace(&mut self.details.menu_over_field, over_field) == over_field;
        if there && open.is_some_and(|open| open.kind == kind) || self.has_dialog() {
            return Task::none();
        }
        self.choices.close();
        self.projects.close();
        self.details.trouble = None;
        self.details.menu = Some(Open { kind, query: String::new(), marked: 0, moved: false });
        self.mark_used();
        for session in self.sessions_mut() {
            session.set_focused(false);
        }
        let look = match kind {
            // One may have been installed.
            Menu::Editors => self.look_for_apps(),
            Menu::Checkouts | Menu::Branches => match self.shown_folder().map(str::to_owned) {
                Some(folder) => self.read_folder(&folder),
                None => Task::none(),
            },
        };
        let focus = match kind {
            Menu::Branches => operation::focus(SEARCH),
            _ => Task::none(),
        };
        Task::batch([look, focus, self.show_marked_detail()])
    }

    /// Marks the option in use, unless something is searched or the keys marked another one.
    pub(super) fn mark_used(&mut self) {
        if self.details.menu.as_ref().is_none_or(|open| open.moved || !open.query.is_empty()) {
            return;
        }
        let place = self.detail_choices().iter().position(|choice| choice.used);
        if let Some(open) = &mut self.details.menu {
            open.marked = place.unwrap_or(0);
        }
    }

    fn show_marked_detail(&self) -> Task<Message> {
        let Some(open) = &self.details.menu else {
            return Task::none();
        };
        let y = (open.marked as f32 * ITEM - (SEEN - ITEM) / 2.0).max(0.0);
        operation::scroll_to(OPTIONS, scrollable::AbsoluteOffset { x: 0.0, y })
    }

    pub(super) fn menu_key(&mut self, key: Key) -> Task<Message> {
        match key {
            Key::Escape => self.details.menu = None,
            Key::Enter => {
                let marked = self.details.menu.as_ref().map_or(0, |open| open.marked);
                let choice = self.detail_choices().into_iter().nth(marked);
                if let Some(pick) = choice.and_then(|choice| choice.pick) {
                    return self.pick_detail(pick);
                }
            }
            Key::Up | Key::Down => {
                let last = self.detail_choices().len().saturating_sub(1);
                if let Some(open) = &mut self.details.menu {
                    open.moved = true;
                    open.marked = match key {
                        Key::Up => open.marked.saturating_sub(1),
                        _ => (open.marked + 1).min(last),
                    };
                    return self.show_marked_detail();
                }
            }
            _ => {}
        }
        Task::none()
    }

    pub(super) fn search_menu(&mut self, query: String) -> Task<Message> {
        let Some(open) = &mut self.details.menu else {
            return Task::none();
        };
        open.query = query;
        open.marked = 0;
        open.moved = false;
        self.mark_used();
        self.show_marked_detail()
    }

    fn repository(&self) -> Option<&Repository> {
        self.details.repositories.get(self.shown_folder()?)?.as_ref().ok()
    }

    fn detail_choices(&self) -> Vec<Choice> {
        let Some(open) = &self.details.menu else {
            return Vec::new();
        };
        match open.kind {
            Menu::Checkouts => self.checkout_choices(),
            Menu::Editors => {
                let used = self.editor().map(|app| app.editor.id);
                let choice = |app: &talo_core::editors::Installed| Choice {
                    label: app.editor.name.to_owned(),
                    note: None,
                    used: used == Some(app.editor.id),
                    pick: Some(Pick::Editor(app.editor.id)),
                };
                self.details.apps.iter().map(choice).collect()
            }
            Menu::Branches => self.branch_choices(open.query.trim()),
        }
    }

    fn checkout_choices(&self) -> Vec<Choice> {
        let repository = self.repository();
        let here = repository.map(|repository| repository.here);
        let worktrees = repository.into_iter().flat_map(|repository| &repository.worktrees);
        // Git goes on listing the ones deleted by hand.
        let worktrees = worktrees.enumerate().filter(|(_, worktree)| worktree.exists);
        let checkouts = worktrees.map(|(index, worktree)| Choice {
            label: folder_name(&worktree.path.to_string_lossy()).to_owned(),
            note: Some(head_label(&worktree.head)),
            used: here == Some(index),
            pick: Some(Pick::Checkout(worktree.path.clone())),
        });
        let other = self.draft().map(|_| Choice {
            label: CHOOSE_FOLDER.to_owned(),
            note: None,
            used: false,
            pick: Some(Pick::OtherFolder),
        });
        checkouts.chain(other).collect()
    }

    fn branch_choices(&self, query: &str) -> Vec<Choice> {
        let Some(repository) = self.repository() else {
            return Vec::new();
        };
        let blocked = self.branch_block().is_some();
        let lower = query.to_lowercase();
        let found = |name: &str| name.to_lowercase().contains(&lower);
        let current = match repository.head() {
            Some(Head::Branch(branch)) => Some(branch.as_str()),
            _ => None,
        };
        let local = repository.branches.local.iter().map(|branch| {
            let used = current == Some(branch.name.as_str());
            let elsewhere = branch.checkout.is_some() && !used;
            Choice {
                label: branch.name.clone(),
                note: elsewhere.then(|| IN_ANOTHER.to_owned()),
                used,
                pick: (!elsewhere && !blocked).then(|| Pick::Branch(branch.name.clone())),
            }
        });
        let origin = repository.branches.origin.iter().map(|name| Choice {
            label: name.clone(),
            note: Some("origin".to_owned()),
            used: false,
            pick: (!blocked).then(|| Pick::OriginBranch(name.clone())),
        });
        let mut choices: Vec<_> =
            local.chain(origin).filter(|choice| found(&choice.label)).take(MOST).collect();
        if choices.is_empty() && !query.is_empty() {
            choices.push(Choice {
                label: create_branch(query),
                note: None,
                used: false,
                pick: (!blocked).then(|| Pick::NewBranch(query.to_owned())),
            });
        }
        choices
    }

    /// Why the branch of the folder cannot be changed now.
    pub fn branch_block(&self) -> Option<&'static str> {
        self.agent_works_in(self.shown_folder()?).then_some(AGENT_WORKING)
    }

    pub(super) fn pick_detail(&mut self, pick: Pick) -> Task<Message> {
        self.details.menu = None;
        match pick {
            Pick::Checkout(path) => self.go_to_checkout(path),
            Pick::OtherFolder => self.handle(Message::PickRepository),
            Pick::Editor(id) => self.open_in(id),
            Pick::Branch(branch) => {
                let head = self.repository().and_then(Repository::head);
                if head == Some(&Head::Branch(branch.clone())) {
                    return Task::none();
                }
                self.switch(branch, None)
            }
            Pick::OriginBranch(branch) => self.switch(branch, Some(true)),
            Pick::NewBranch(branch) => self.switch(branch, Some(false)),
        }
    }

    /// The new thread is in the checkout `path`; from a thread that is saved, another one starts there.
    fn go_to_checkout(&mut self, path: PathBuf) -> Task<Message> {
        let here = self.repository().and_then(|it| it.worktrees.get(it.here));
        if here.is_some_and(|here| here.path == path) || self.has_dialog() {
            return Task::none();
        }
        let project = self.details_project().map(str::to_owned);
        if let (Some(_), Some(project)) = (&self.chat, project) {
            return self.tree_event(by_project::Event::NewThread { project, worktree: path });
        }
        if self.chat.is_some() {
            // What it would propose is not wanted.
            let _ = self.open_draft();
        }
        let project = self.selected_project.clone();
        let propose = self.propose(path.to_string_lossy().into_owned(), true);
        // It is in the project it was in: they are the same repository.
        self.selected_project = project;
        Task::batch([operation::focus(crate::FIELD), propose])
    }

    /// Changes the branch of the folder; `new`: it is created here, or (`true`) as the one of origin.
    fn switch(&mut self, branch: String, new: Option<bool>) -> Task<Message> {
        let Some(folder) = self.shown_folder().map(str::to_owned) else {
            return Task::none();
        };
        // An agent may have begun with the menu open.
        if let Some(reason) = self.branch_block() {
            self.details.trouble = Some((Under::Branch, reason.to_owned()));
            return Task::none();
        }
        if self.details.switching.is_some() {
            return Task::none();
        }
        self.details.trouble = None;
        self.details.switching = Some((folder.clone(), branch.clone()));
        Task::perform(
            async move {
                let path = folder.clone();
                let result = match new {
                    None => git_switch_branch(path, branch).await,
                    Some(of_origin) => git_new_branch(path, branch, of_origin).await,
                };
                (folder, result.map(head_of).map_err(|error| reason(&error)))
            },
            |(folder, result)| Message::Details(Event::Switched { folder, result }),
        )
    }

    pub(super) fn switched(&mut self, folder: &str, result: Result<Head, String>) -> Task<Message> {
        self.details.switching = None;
        let shown = self.shown_folder() == Some(folder);
        let head = match result {
            Ok(head) => head,
            Err(error) => {
                if shown {
                    self.details.trouble = Some((Under::Branch, error));
                }
                return Task::none();
            }
        };
        if let Some(Ok(repository)) = self.details.repositories.get_mut(folder)
            && let Some(here) = repository.worktrees.get_mut(repository.here)
        {
            here.head = head.clone();
        }
        let mut tasks = vec![self.folder_is_on(folder, &head)];
        if shown {
            // What was being read is of the branch before.
            self.details.reading.forget();
            self.details.counting.forget();
            tasks.extend([self.read_folder(folder), self.count_changes(folder), self.show_tab()]);
        }
        Task::batch(tasks)
    }

    pub(super) fn detail_menu_view(&self, open: &Open) -> Element<'_, Message> {
        let p = self.palette;
        let choices = self.detail_choices();
        let nothing = choices.is_empty();
        let lines = choices.into_iter().enumerate().map(|(index, choice)| {
            let mark = match (&choice.pick, open.kind) {
                (Some(Pick::Editor(id)), _) => {
                    let app = self.details.apps.iter().find(|app| app.editor.id == *id);
                    app.map(|app| container(self.app_icon(app)).center_x(18).into())
                }
                (Some(Pick::NewBranch(_)), _) => Some(icon(Icon::Plus, 14.0, p.muted_foreground)),
                _ => None,
            };
            let dim = choice.pick.is_none() || choice.pick == Some(Pick::OtherFolder);
            let note = choice.note.map(|note| {
                text(truncate(&note, 20))
                    .size(11)
                    .wrapping(text::Wrapping::None)
                    .color(p.muted_foreground)
            });
            let name = text(truncate(&choice.label, 34))
                .size(13)
                .wrapping(text::Wrapping::None)
                .color(if dim { p.muted_foreground } else { p.foreground });
            let check = choice.used.then(|| icon(Icon::Check, 14.0, p.foreground));
            let content = row![mark, container(name).width(Fill).clip(true), note, check];
            button(content.spacing(8).align_y(Center).height(Fill))
                .width(Fill)
                .height(ITEM)
                .padding([0, 8])
                .style(styles::menu_item(p, index == open.marked))
                .on_press_maybe(choice.pick.map(|pick| Message::Details(Event::Pick(pick))))
                .into()
        });
        let lines = scrollable(column(lines)).id(OPTIONS).style(styles::scrollbar(p));
        let note = |words| container(text(words).size(12).color(p.muted_foreground)).padding([6, 8]);
        let mut content = column![].spacing(4);
        if open.kind == Menu::Branches {
            let search = text_input(SEARCH_BRANCHES, &open.query)
                .id(SEARCH)
                .size(13)
                .padding([6, 8])
                .style(styles::answer_field(p))
                .on_input(|query| Message::Details(Event::Search(query)));
            content = content.push(search);
            content = content.push(self.branch_block().map(note));
        }
        content = content.push(container(lines).max_height(SEEN));
        let unread = open.kind != Menu::Editors && self.repository().is_none();
        let foot = match open.kind {
            _ if unread => self.details.slow.then_some(LOADING),
            Menu::Branches if nothing => Some(NO_BRANCHES),
            Menu::Checkouts if self.chat.is_some() => {
                let several = self.repository().is_some_and(|it| it.worktrees.len() > 1);
                several.then_some(OPENS_ANOTHER)
            }
            _ => None,
        };
        let content = content.push(foot.map(note));
        let look = Look {
            open: true,
            there: true,
            enters: true,
            moves: self.moves(),
            from_right: None,
        };
        let content = container(content).id("menu").width(WIDTH - 2.0 * AROUND).padding(4);
        let style = iced::widget::container::Style {
            border: iced::border::rounded(crate::theme::RADIUS)
                .width(1)
                .color(styles::over(p.card, p.border)),
            ..styles::floating_card(p)
        };
        reveal(content, style, look)
    }
}

fn head_of(repository: git::Repository) -> Head {
    let DraftRepository { branch, .. } = repository.into();
    Head::Branch(branch)
}

/// Why git refused, without its marks: it says what to do about it itself.
fn reason(error: &str) -> String {
    let lines = error.lines().filter(|line| *line != "Aborting");
    let lines = lines.map(|line| {
        let line = line.trim_start();
        line.strip_prefix("error: ").or(line.strip_prefix("fatal: ")).unwrap_or(line)
    });
    lines.collect::<Vec<_>>().join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn s11_what_git_says_is_shown_without_its_marks() {
        let said = "error: Your local changes would be overwritten:\n\ta.txt\nPlease commit them.\nAborting";
        assert_eq!(reason(said), "Your local changes would be overwritten:\na.txt\nPlease commit them.");
        assert_eq!(reason("fatal: 'a b' is not valid"), "'a b' is not valid");
    }
}
