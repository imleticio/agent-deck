//! The scripts of a project in the card: running one in a terminal of the side panel, and the questions
//! to add, change and delete them.

use iced::keyboard::{self, key};
use iced::widget::{button, column, container, hover, operation, row, scrollable, space, text, text_input};
use iced::{Center, Element, Fill, Task};
use talo_core::Core;
use talo_core::database::ProjectScript;

use super::reveal::{Look, reveal};
use super::{CHARS, Event, ICON, ROW, Under};
use crate::delete_dialog::CANCEL;
use crate::field_keys::dialog_keys;
use crate::icons::{Icon, icon};
use crate::{App, Message, medium, paste_dialog, styles, truncate};

pub const ADD_SCRIPT: &str = "Add project script";
pub const EDIT_SCRIPT: &str = "Edit project script";
pub const SAVE: &str = "Save";
pub const DELETE: &str = "Delete";

/// The ids of its fields.
pub const NAME: &str = "script-name";
pub const COMMAND: &str = "script-command";

/// The scripts that are seen; the rest are scrolled to.
const SEEN: usize = 6;

#[derive(Debug, Clone)]
pub enum Script {
    /// Those of a project, or why they are not known.
    Listed { number: u64, project: String, result: Result<Vec<ProjectScript>, String> },
    Run(String),
    /// Opens the fields: empty, or of a script.
    Add,
    Edit(String),
    /// Asks whether to delete it.
    Delete(String),
    Name(String),
    Command(String),
    /// Tab: to the other field.
    Next,
    /// Saves the fields, or deletes the script.
    Confirm,
    /// Esc.
    Cancel,
    /// It was written, with those that the project has now, or why not.
    Stored { project: String, result: Result<Vec<ProjectScript>, String> },
}

#[derive(Debug)]
pub(super) enum Dialog {
    Fields {
        project: String,
        /// `None`: a new one.
        id: Option<String>,
        name: String,
        command: String,
        storing: bool,
        error: Option<String>,
    },
    Delete { project: String, script: ProjectScript },
}

/// What is written.
enum Change {
    Add { name: String, command: String },
    Edit { id: String, name: String, command: String },
    Delete { id: String },
}

fn said(event: Script) -> Message {
    Message::Details(Event::Script(event))
}

/// The keys of the dialog, wherever the focus is in it.
fn key(event: &iced::Event) -> Option<Message> {
    let iced::Event::Keyboard(keyboard::Event::KeyPressed { key: keyboard::Key::Named(key), .. }) = event
    else {
        return None;
    };
    match key {
        key::Named::Tab => Some(said(Script::Next)),
        key::Named::Escape => Some(said(Script::Cancel)),
        _ => None,
    }
}

impl App {
    /// The scripts of the project of what is shown.
    pub fn scripts(&self) -> &[ProjectScript] {
        let scripts = self.details_project().and_then(|project| self.details.scripts.get(project));
        scripts.map_or(&[], Vec::as_slice)
    }

    pub(super) fn read_scripts(&mut self) -> Task<Message> {
        let project = self.details_project().map(str::to_owned);
        let (Some(core), Some(project)) = (self.core.clone(), project) else {
            return Task::none();
        };
        let Some(number) = self.details.listing.begin(&project) else {
            return Task::none();
        };
        Task::perform(
            async move {
                let result = core.project_scripts(project.clone()).await;
                (project, result.map_err(|error| error.to_string()))
            },
            move |(project, result)| said(Script::Listed { number, project, result }),
        )
    }

    pub(super) fn script_event(&mut self, event: Script) -> Task<Message> {
        match event {
            Script::Listed { number, project, result } => {
                let Some(again) = self.details.listing.end(number) else {
                    return Task::none();
                };
                match result {
                    Ok(scripts) => {
                        self.details.scripts.insert(project, scripts);
                    }
                    Err(error) => {
                        let error = format!("Could not read the scripts: {error}");
                        self.details.trouble = Some((Under::Scripts, error));
                    }
                }
                if again {
                    return self.read_scripts();
                }
            }
            Script::Run(id) => {
                let script = self.scripts().iter().find(|script| script.id == id);
                if let Some(command) = script.map(|script| script.command.clone()) {
                    return self.run_in_terminal(&command);
                }
            }
            Script::Add => return self.open_fields(None),
            Script::Edit(id) => {
                let script = self.scripts().iter().find(|script| script.id == id).cloned();
                return script.map_or_else(Task::none, |script| self.open_fields(Some(script)));
            }
            Script::Delete(id) => {
                let script = self.scripts().iter().find(|script| script.id == id).cloned();
                let project = self.details_project().map(str::to_owned);
                if let (Some(script), Some(project), false) = (script, project, self.has_dialog()) {
                    self.details.dialog = Some(Dialog::Delete { project, script });
                    return self.release_keyboard();
                }
            }
            Script::Name(text) => {
                if let Some(Dialog::Fields { name, error, .. }) = &mut self.details.dialog {
                    *name = text;
                    *error = None;
                }
            }
            Script::Command(text) => {
                if let Some(Dialog::Fields { command, error, .. }) = &mut self.details.dialog {
                    *command = text;
                    *error = None;
                }
            }
            Script::Next => {
                if matches!(self.details.dialog, Some(Dialog::Fields { .. })) {
                    return operation::is_focused(NAME)
                        .then(|name| operation::focus(if name { COMMAND } else { NAME }));
                }
            }
            Script::Confirm => return self.confirm_script(),
            Script::Cancel => self.details.dialog = None,
            Script::Stored { project, result } => return self.script_stored(project, result),
        }
        Task::none()
    }

    fn open_fields(&mut self, script: Option<ProjectScript>) -> Task<Message> {
        let project = self.details_project().map(str::to_owned);
        let Some(project) = project.filter(|_| !self.has_dialog()) else {
            return Task::none();
        };
        let (id, name, command) = match script {
            Some(ProjectScript { id, name, command }) => (Some(id), name, command),
            None => (None, String::new(), String::new()),
        };
        self.details.menu = None;
        self.details.trouble = None;
        self.details.dialog =
            Some(Dialog::Fields { project, id, name, command, storing: false, error: None });
        let release = self.release_keyboard();
        release.chain(operation::focus(NAME))
    }

    fn confirm_script(&mut self) -> Task<Message> {
        match &mut self.details.dialog {
            Some(Dialog::Fields { project, id, name, command, storing, .. }) => {
                if *storing || name.trim().is_empty() || command.trim().is_empty() {
                    return Task::none();
                }
                *storing = true;
                let (name, command) = (name.clone(), command.clone());
                let change = match id.clone() {
                    Some(id) => Change::Edit { id, name, command },
                    None => Change::Add { name, command },
                };
                let project = project.clone();
                self.store_script(project, change)
            }
            Some(Dialog::Delete { project, script }) => {
                let (project, id) = (project.clone(), script.id.clone());
                self.details.dialog = None;
                self.store_script(project, Change::Delete { id })
            }
            None => Task::none(),
        }
    }

    fn store_script(&mut self, project: String, change: Change) -> Task<Message> {
        let Some(core) = self.core.clone() else {
            return Task::none();
        };
        self.details.storing += 1;
        Task::perform(
            async move {
                let result = store(core, project.clone(), change).await;
                (project, result)
            },
            |(project, result)| said(Script::Stored { project, result }),
        )
    }

    fn script_stored(
        &mut self,
        project: String,
        result: Result<Vec<ProjectScript>, String>,
    ) -> Task<Message> {
        self.details.storing -= 1;
        match result {
            Ok(scripts) => {
                // One read before does not have it.
                self.details.listing.forget();
                self.details.scripts.insert(project, scripts);
                if matches!(self.details.dialog, Some(Dialog::Fields { storing: true, .. })) {
                    self.details.dialog = None;
                }
            }
            Err(reason) => {
                let reason = format!("Could not save it: {reason}");
                match &mut self.details.dialog {
                    Some(Dialog::Fields { storing, error, .. }) if *storing => {
                        *storing = false;
                        *error = Some(reason);
                    }
                    _ => self.details.trouble = Some((Under::Scripts, reason)),
                }
            }
        }
        if self.closing { self.request_close() } else { Task::none() }
    }

    /// The scripts, and `Add project script`; nothing without a project to keep them.
    pub(super) fn scripts_view(&self) -> Option<Element<'_, Message>> {
        self.details_project()?;
        let p = self.palette;
        let scripts = self.scripts();
        let lines = column(scripts.iter().map(|script| self.script_view(script)));
        let lines: Element<'_, Message> = if scripts.len() > SEEN {
            let lines = scrollable(lines).style(styles::scrollbar(p));
            container(lines).max_height(ROW * (SEEN as f32 + 0.5)).into()
        } else {
            lines.into()
        };
        let mark = icon(Icon::Plus, ICON, p.muted_foreground);
        let add = self.card_line(mark, text(ADD_SCRIPT).size(13).into(), None);
        let add = container(self.pressed(add, false, Some(said(Script::Add)))).id("details-add-script");
        Some(column![lines, add, self.trouble_view(Under::Scripts)].into())
    }

    /// A script, which runs it; with the pointer over it, also what changes and deletes it.
    fn script_view<'a>(&'a self, script: &'a ProjectScript) -> Element<'a, Message> {
        let p = self.palette;
        let name = text(truncate(&script.name, CHARS + 3)).size(13).wrapping(text::Wrapping::None);
        let line = self.card_line(icon(Icon::Play, ICON, p.muted_foreground), name.into(), None);
        let run = self.pressed(line, false, Some(said(Script::Run(script.id.clone()))));
        let action = |kind, id: &str, event| {
            let press = button(container(icon(kind, 14.0, p.muted_foreground)).center(Fill))
                .width(26)
                .height(26)
                .padding(0)
                // It covers the name.
                .style(styles::card_row(p, true))
                .on_press(said(event));
            container(press).id(format!("{id}-{}", script.id))
        };
        let actions = row![
            action(Icon::Edit, "edit-script", Script::Edit(script.id.clone())),
            action(Icon::Trash, "delete-script", Script::Delete(script.id.clone())),
        ];
        hover(run, container(actions).align_right(Fill).padding([3, 4]))
    }

    /// The fields of a script, or the question before deleting one, while they are open.
    pub(crate) fn script_dialog_view(&self) -> Option<Element<'_, Message>> {
        let p = self.palette;
        let cancel = button(text(CANCEL).size(13))
            .padding([6, 14])
            .style(styles::outline(p))
            .on_press(said(Script::Cancel));
        let (id, name, command, storing, error) = match self.details.dialog.as_ref()? {
            Dialog::Delete { script, .. } => {
                let delete = button(text(DELETE).size(13))
                    .padding([6, 14])
                    .style(styles::danger(p))
                    .on_press(said(Script::Confirm));
                let buttons = row![space::horizontal(), cancel, delete].spacing(8);
                let title = format!("Delete \"{}\"?", truncate(&script.name, 28));
                let body = truncate(&script.command, 120);
                return Some(paste_dialog::card(p, title, body, buttons.into()));
            }
            Dialog::Fields { id, name, command, storing, error, .. } => {
                (id, name, command, *storing, error)
            }
        };
        let field = |label, hint, value: &str, id, event: fn(String) -> Script, enter| {
            let input = text_input(hint, value)
                .id(id)
                .size(13)
                .padding([7, 9])
                .style(styles::title_field(p))
                .on_input(move |text| said(event(text)))
                .on_submit(said(enter));
            column![text(label).size(12).color(p.muted_foreground), input].spacing(6)
        };
        let ready = !storing && !name.trim().is_empty() && !command.trim().is_empty();
        let save = button(text(SAVE).size(13))
            .padding([6, 14])
            .style(styles::primary(p))
            .on_press_maybe(ready.then(|| said(Script::Confirm)));
        let title = if id.is_some() { EDIT_SCRIPT } else { ADD_SCRIPT };
        let error = error.as_ref().map(|error| text(error).size(12).color(p.destructive));
        let content = column![
            text(title).size(15).font(medium()),
            field("Name", "Test", name, NAME, Script::Name, Script::Next),
            field("Command", "npm test", command, COMMAND, Script::Command, Script::Confirm),
            error,
            row![space::horizontal(), cancel, save].spacing(8).align_y(Center),
        ]
        .spacing(14);
        let content = container(content).padding(18).width(360);
        let look =
            Look { open: true, there: true, enters: true, moves: self.moves(), from_right: Some(180.0) };
        let style = paste_dialog::dialog(p)(&self.theme);
        let card = dialog_keys(reveal(content, style, look), key);
        Some(container(card).center(Fill).style(paste_dialog::backdrop).into())
    }
}

/// Writes `change` and reads those that `project` has then.
async fn store(core: Core, project: String, change: Change) -> Result<Vec<ProjectScript>, String> {
    let written = match change {
        Change::Add { name, command } => core.add_project_script(project.clone(), name, command).await,
        Change::Edit { id, name, command } => core.change_project_script(id, name, command).await,
        Change::Delete { id } => core.delete_project_script(id).await,
    };
    written.map_err(|error| error.to_string())?;
    core.project_scripts(project).await.map_err(|error| error.to_string())
}
