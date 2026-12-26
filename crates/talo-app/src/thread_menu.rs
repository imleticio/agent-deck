//! What can be done with the open thread, at the end of the top bar (S20): `Settle`, and a menu with the rest.

use iced::widget::{button, column, container, row, text};
use iced::{Center, Element, Fill, Task};

use crate::agent_terminals::{self, STOP};
use crate::delete_dialog::{self, BLOCKED, DELETE};
use crate::details::{Look, reveal};
use crate::icons::{Icon, icon};
use crate::organize::{self, MOVE_TO_ACTIVE, PIN, SETTLE, UNPIN};
use crate::popover::{Key, dropdown};
use crate::rename::{self, RENAME};
use crate::{App, Message, styles};

/// The button that opens the menu, and the one beside it.
pub const MORE: &str = "thread-more";
pub const SETTLE_OPEN: &str = "thread-settle-open";

const WIDTH: f32 = 220.0;
const ITEM: f32 = 32.0;

#[derive(Debug, Clone)]
pub enum Event {
    Toggle,
    Key(Key),
    /// A click on a line.
    Pick(usize),
}

/// The menu while it is open.
#[derive(Debug)]
pub(crate) struct Open {
    /// The thread it is of: with another one it is closed.
    thread: String,
    marked: usize,
}

struct Choice {
    mark: Icon,
    label: &'static str,
    keys: &'static str,
    /// `None`: not now.
    does: Option<Message>,
}

impl App {
    /// The marked line of the menu, while it is open.
    fn thread_menu(&self) -> Option<usize> {
        let open = self.thread_menu.as_ref()?;
        let shown = self.selected() == Some(open.thread.as_str()) && !self.has_dialog();
        shown.then_some(open.marked)
    }

    fn thread_choices(&self) -> Vec<Choice> {
        let Some(id) = self.selected().map(str::to_owned) else {
            return Vec::new();
        };
        let place = self.place_of(&id).unwrap_or_default();
        let organize = |event| Some(Message::Organize(event));
        let (pin, pins) = match place.pinned {
            Some(_) => (UNPIN, organize::Event::Unpin(id.clone())),
            None => (PIN, organize::Event::Pin(id.clone())),
        };
        let delete = self.can_delete().then_some(Message::Delete(delete_dialog::Event::Ask));
        let stop = self.can_stop(&id).map(|now| Choice {
            mark: Icon::Stop,
            label: STOP,
            keys: "",
            does: now.then(|| Message::AgentTerminal(agent_terminals::Event::Stop(id.clone()))),
        });
        let rename = Some(Message::Rename(rename::Event::Start));
        let mut choices = vec![
            Choice { mark: Icon::Change, label: RENAME, keys: "", does: rename },
            Choice { mark: Icon::Pin, label: pin, keys: "⇧⌘P", does: organize(pins) },
        ];
        choices.extend(stop);
        choices.push(Choice { mark: Icon::Trash, label: DELETE, keys: "", does: delete });
        choices
    }

    pub(crate) fn thread_menu_event(&mut self, event: Event) -> Task<Message> {
        let marked = self.thread_menu();
        let choices = self.thread_choices();
        let picked = match event {
            Event::Toggle => {
                let thread = self.selected().filter(|_| marked.is_none()).map(str::to_owned);
                self.thread_menu = thread.map(|thread| Open { thread, marked: 0 });
                return Task::none();
            }
            Event::Pick(index) => Some(index),
            Event::Key(Key::Enter) => marked,
            Event::Key(Key::Up) => return self.mark_choice(marked, choices.len(), choices.len().wrapping_sub(1)),
            Event::Key(Key::Down) => return self.mark_choice(marked, choices.len(), 1),
            Event::Key(Key::Escape) => {
                self.thread_menu = None;
                return Task::none();
            }
            Event::Key(Key::Left | Key::Right | Key::Digit(_)) => return Task::none(),
        };
        let does = picked.and_then(|index| choices.into_iter().nth(index)?.does);
        match does {
            Some(message) => {
                self.thread_menu = None;
                self.update(message)
            }
            None => Task::none(),
        }
    }

    fn mark_choice(&mut self, marked: Option<usize>, count: usize, by: usize) -> Task<Message> {
        if let (Some(marked), Some(open)) = (marked, &mut self.thread_menu)
            && count > 0
        {
            open.marked = (marked + by) % count;
        }
        Task::none()
    }

    /// The buttons of the open thread, at the right end of the top bar.
    pub(crate) fn thread_actions(&self) -> Element<'_, Message> {
        let settle = self.selected().map(|id| {
            let id = id.to_owned();
            let settled = self.place_of(&id).is_some_and(|place| place.settled.is_some());
            let (name, does) = if settled {
                (MOVE_TO_ACTIVE, Some(organize::Event::MoveToActive(id)))
            } else {
                (SETTLE, (!self.is_pending(&id)).then_some(organize::Event::Settle(id)))
            };
            self.bar_button(SETTLE_OPEN, Icon::Done, name, settled, does.map(Message::Organize))
        });
        let marked = self.thread_menu();
        let more = Message::ThreadMenu(Event::Toggle);
        let more = self.bar_button(MORE, Icon::More, "More", marked.is_some(), Some(more));
        let menu = marked.map(|marked| self.thread_menu_view(marked));
        let more = dropdown(more, menu, |key| Message::ThreadMenu(Event::Key(key)));
        container(row![settle, more].spacing(4)).id("thread-actions").into()
    }

    fn thread_menu_view(&self, marked: usize) -> Element<'_, Message> {
        let p = self.palette;
        let choices = self.thread_choices();
        let blocked = choices.iter().any(|choice| choice.does.is_none());
        let lines = choices.into_iter().enumerate().map(|(index, choice)| {
            let color = match choice.label {
                _ if choice.does.is_none() => p.muted_foreground,
                DELETE => p.destructive,
                _ => p.foreground,
            };
            let quiet = if choice.label == DELETE { color } else { p.muted_foreground };
            let line = row![
                icon(choice.mark, 14.0, quiet),
                container(text(choice.label).size(13).color(color)).width(Fill),
                text(choice.keys).size(11).color(p.muted_foreground)
            ];
            button(line.spacing(10).align_y(Center).height(Fill))
                .width(Fill)
                .height(ITEM)
                .padding([0, 8])
                .style(styles::menu_item(p, index == marked))
                .on_press_maybe(choice.does.map(|_| Message::ThreadMenu(Event::Pick(index))))
                .into()
        });
        let why = blocked.then(|| {
            container(text(BLOCKED).size(12).color(p.muted_foreground)).padding([6, 8])
        });
        let content = container(column![column(lines), why]).width(WIDTH).padding(4);
        let look = Look { open: true, there: true, enters: true, moves: self.moves(), from_right: Some(16.0) };
        let style = container::Style {
            border: iced::border::rounded(crate::theme::RADIUS)
                .width(1)
                .color(styles::over(p.card, p.border)),
            ..styles::floating_card(p)
        };
        reveal(content, style, look)
    }
}
