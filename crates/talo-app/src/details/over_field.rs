//! The row over the message field of a new thread (S14): the branch, with the menu of the card's, and the repository.

use std::time::Instant;

use iced::widget::{button, column, container, row, space, text, tooltip};
use iced::{Center, Element, Fill, Padding};

use super::menus::Menu;
use super::{Event, Repository, Under};
use crate::icons::{Icon, icon};
use crate::popover::popover;
use crate::{
    App, CHOOSE_REPOSITORY, Message, folder_name, medium, motion, projects, repository_label, ring, styles, truncate,
};

const HEIGHT: f32 = 32.0;
/// Between it and the field.
const UNDER: Padding = Padding { top: 0.0, right: 0.0, bottom: 4.0, left: 0.0 };
/// From the edges of the message field, where its round corners end.
const SIDE: f32 = 8.0;
/// The characters of each name before it is cut.
const BRANCH_CHARS: usize = 44;
const NAME_CHARS: usize = 32;

impl App {
    /// The message field with the row over it.
    pub(crate) fn field_with_place(&self) -> Element<'_, Message> {
        let field = match self.chosen_terminal() {
            Some(agent) => self.start_view(agent),
            None => self.composer_view(),
        };
        column![self.place_view(), field].into()
    }

    /// The message field of a thread. The row stays with the new ones: as the first message is sent, it
    /// goes under the field, which is on its way to the end.
    pub(crate) fn field_without_place(&self, born: Option<Instant>) -> Element<'_, Message> {
        let place = born.map_or_else(|| space().into(), |_| self.place_view());
        column![motion::tuck(place, born), self.composer_view()].into()
    }

    /// Where the thread works.
    fn place_view(&self) -> Element<'_, Message> {
        let Some(folder) = self.shown_folder() else {
            return self.choose_place();
        };
        let known = self.details.repositories.get(folder);
        let repository = known.and_then(|known| known.as_ref().ok());
        let place = row![
            container(self.place_branch(folder, repository)).width(Fill).clip(true),
            known.map(|_| self.place_name(folder, repository)),
            self.leave_place(),
        ];
        let place = container(place.spacing(4).align_y(Center)).height(HEIGHT);
        let trouble = self.details.menu_over_field || !self.details_shown_now();
        let trouble = trouble.then(|| self.trouble_view(Under::Branch)).flatten();
        container(column![trouble, place]).id("place").padding(UNDER).into()
    }

    fn place_branch<'a>(
        &'a self,
        folder: &str,
        repository: Option<&Repository>,
    ) -> Option<Element<'a, Message>> {
        let p = self.palette;
        let name = self.branch_name(folder, repository)?;
        let switching = self.details.switching.as_ref().is_some_and(|(at, _)| at == folder);
        let end = if switching {
            ring::spinner(13.0, p.muted_foreground, self.moves())
        } else {
            icon(Icon::ChevronDown, 13.0, p.muted_foreground)
        };
        let name = text(truncate(&name, BRANCH_CHARS)).size(13).font(medium());
        let line = row![
            icon(Icon::Branch, 15.0, p.muted_foreground),
            name.wrapping(text::Wrapping::None),
            end
        ];
        // Without what git has there is nothing to choose from.
        let press = (repository.is_some() && !switching)
            .then_some(Message::Details(Event::BranchesOverField));
        let branch = button(line.spacing(8).align_y(Center))
            .padding(Padding::from([6.0, SIDE]))
            .style(styles::ghost(p))
            .on_press_maybe(press);
        let menu = self.details.menu.as_ref().filter(|_| self.details.menu_over_field);
        let menu = menu.filter(|open| open.kind == Menu::Branches);
        Some(popover(
            container(branch).id("place-branch"),
            menu.map(|open| self.detail_menu_view(open)),
            false,
            |key| Message::Details(Event::Key(key)),
        ))
    }

    /// The name on GitHub, with its mark, or the one of the folder. Its path is seen with the pointer on it.
    fn place_name<'a>(&'a self, folder: &str, repository: Option<&Repository>) -> Element<'a, Message> {
        let p = self.palette;
        let on_github = repository.and_then(|repository| repository.github.as_deref());
        let (mark, name) = match (on_github, repository.and_then(|it| it.worktrees.first())) {
            (Some(name), _) => (Icon::GitHub, name.to_owned()),
            // All its checkouts are the same repository.
            (None, Some(main)) => (Icon::Folder, folder_name(&main.path.to_string_lossy()).to_owned()),
            (None, None) => (Icon::Folder, folder_name(folder).to_owned()),
        };
        let name = text(truncate(&name, NAME_CHARS)).size(13).font(medium()).color(p.muted_foreground);
        let line = row![
            icon(mark, 15.0, p.muted_foreground),
            name.wrapping(text::Wrapping::None)
        ];
        let line = container(line.spacing(8).align_y(Center)).id("place-name").padding([0.0, SIDE]);
        let path = container(text(repository_label(folder, None)).size(12))
            .padding([4, 8])
            .style(styles::menu(p));
        tooltip(line, path, tooltip::Position::Top).gap(4).into()
    }

    /// Takes the new thread out of its repository.
    fn leave_place(&self) -> Element<'_, Message> {
        let leave = button(container(text("×").size(16)).center(Fill))
            .width(HEIGHT)
            .height(HEIGHT)
            .padding(0)
            .style(styles::ghost(self.palette))
            .on_press(Message::ClearRepository);
        container(leave).id("remove-repository").into()
    }

    /// What a new thread without a folder may work in.
    fn choose_place(&self) -> Element<'_, Message> {
        let p = self.palette;
        let choice = |mark, label, message| {
            let line = row![
                icon(mark, 15.0, p.muted_foreground),
                text(label).size(13).font(medium())
            ];
            button(line.spacing(8).align_y(Center))
                .padding(Padding::from([6.0, SIDE]))
                .style(styles::ghost(p))
                .on_press(message)
        };
        let project = (self.draft_place().is_none() && !self.sidebar.projects.is_empty()).then(|| {
            let toggle = Message::Projects(projects::Event::Toggle(projects::Control::Draft));
            let project = choice(Icon::Folder, projects::CHOOSE_PROJECT, toggle);
            self.with_project_menu(projects::Control::Draft, project)
        });
        let repository = choice(Icon::Branch, CHOOSE_REPOSITORY, Message::PickRepository);
        let choices = row![project, repository].spacing(4).align_y(Center);
        container(choices).id("place").height(HEIGHT + UNDER.bottom).align_y(Center).padding(UNDER).into()
    }
}
