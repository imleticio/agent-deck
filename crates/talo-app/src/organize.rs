//! Keeping the list of threads in order (HU #36): settling and pinning them. Where each one goes is
//! talo-core's rule (`services::thread_state`); this keeps what was decided here and stores it.

use std::collections::HashMap;
use std::time::{Duration, SystemTime};

use iced::widget::{button, container, row, space, text};
use iced::{Center, Element, Fill, Padding, Task};
use talo_core::Core;
use talo_core::agents::AgentEvent;
use talo_core::models::{Conversation, Placement};
use talo_core::services::thread_state::timestamp;

use crate::sidebar::Unseen;
use crate::{App, Message, Screen, TOP_BAR, background, off_thread, styles, truncate};

pub const SETTLE: &str = "Settle";
pub const MOVE_TO_ACTIVE: &str = "Move to Active";
pub const PIN: &str = "Pin";
pub const UNPIN: &str = "Unpin";
pub const UNDO: &str = "Undo";

/// How long `Undo` shows after settling a thread.
pub const UNDO_FOR: Duration = Duration::from_secs(5);

/// Characters of the title in the notice with `Undo`.
const NOTICE_CHARS: usize = 60;

#[derive(Debug, Clone)]
pub enum Event {
    /// The buttons of a thread's row.
    Settle(String),
    /// `Settle all`: those of a place that ended.
    SettleAll(Vec<String>),
    MoveToActive(String),
    Pin(String),
    Unpin(String),
    /// Cmd+Shift+S: settles the open thread.
    SettleOpen,
    /// Cmd+Shift+P: pins it, or unpins it.
    PinOpen,
    /// Puts back the thread settled last.
    Undo,
    /// The time to undo the `n`th one ended.
    UndoEnded(u64),
    /// The `Settled` heading: fold or unfold it.
    ToggleSettled,
    /// Where some threads are was stored, or why it was not.
    Stored(Result<(), String>),
}

/// Where the user put a thread: pinned, settled or neither, and since when.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Place {
    pub(crate) pinned: Option<SystemTime>,
    pub(crate) settled: Option<SystemTime>,
}

/// A thread settled last, to put it back as it was.
#[derive(Debug)]
struct Undo {
    id: String,
    before: Place,
    unseen: Option<Unseen>,
}

#[derive(Debug, Default)]
pub(crate) struct Organized {
    /// The threads moved since the app started. It is what counts for them: a list loaded later
    /// could have been read before they were stored.
    places: HashMap<String, Place>,
    /// The ones not stored yet, with until when their results were seen. They are written one
    /// after another and as they are then, so the last one always wins.
    unsaved: HashMap<String, Option<SystemTime>>,
    storing: bool,
    /// Those settled together.
    undo: Vec<Undo>,
    /// How many were settled, so an old timer does not end a newer notice.
    settled: u64,
    settled_open: bool,
}

impl Organized {
    /// Whether something decided here is still being stored.
    pub(crate) fn is_storing(&self) -> bool {
        self.storing
    }

    pub(crate) fn forget(&mut self, id: &str) {
        self.places.remove(id);
        self.unsaved.remove(id);
        self.undo.retain(|undo| undo.id != id);
    }

    pub(crate) fn place(&self, conversation: &Conversation) -> Place {
        let stored = || Place {
            pinned: conversation.pinned_at.as_deref().map(timestamp),
            settled: conversation.settled_at.as_deref().map(timestamp),
        };
        self.places.get(&conversation.id).copied().unwrap_or_else(stored)
    }
}

impl App {
    /// Whether `Settled` shows only its heading.
    pub fn settled_folded(&self) -> bool {
        !self.organized.settled_open
    }

    /// `Settled "<title>"`, or `Settled 12 threads`, while it can be undone.
    pub fn settled_notice(&self) -> Option<String> {
        let undo = match &self.organized.undo[..] {
            [undo] => undo,
            [] => return None,
            several => return Some(format!("Settled {} threads", several.len())),
        };
        let title = &self.known(&undo.id)?.title;
        Some(format!("Settled \"{}\"", truncate(title, NOTICE_CHARS)))
    }

    pub(crate) fn organize(&mut self, event: Event) -> Task<Message> {
        let task = match event {
            Event::Settle(id) => self.settle(&[id]),
            Event::SettleAll(ids) => self.settle(&ids),
            Event::MoveToActive(id) => self.put_back(&id),
            Event::Pin(id) => self.pin(&id),
            Event::Unpin(id) => self.unpin(&id),
            Event::SettleOpen => self.shortcut_thread().and_then(|id| self.settle(&[id])),
            Event::PinOpen => self.shortcut_thread().and_then(|id| {
                if self.place_of(&id)?.pinned.is_some() {
                    self.unpin(&id)
                } else {
                    self.pin(&id)
                }
            }),
            Event::Undo => {
                let undone = std::mem::take(&mut self.organized.undo);
                let mut places = Vec::new();
                for undo in undone {
                    if let Some(unseen) = undo.unseen {
                        self.attention.put_unseen(&undo.id, unseen);
                    }
                    places.push((undo.id, undo.before));
                }
                self.move_all(places, false)
            }
            Event::UndoEnded(settled) => {
                if settled == self.organized.settled {
                    self.organized.undo.clear();
                }
                None
            }
            Event::ToggleSettled => {
                self.organized.settled_open = !self.organized.settled_open;
                None
            }
            Event::Stored(result) => {
                self.organized.storing = false;
                if result.is_err() {
                    self.sidebar_error = Some(background::NOT_SAVED.to_owned());
                }
                let more = self.store_places();
                if more.is_none() && self.closing {
                    return self.request_close();
                }
                more
            }
        };
        task.unwrap_or_else(Task::none)
    }

    /// The thread the shortcuts are for: the one on screen, unless the keys are a terminal's or a
    /// question's.
    fn shortcut_thread(&self) -> Option<String> {
        let shown = self.screen == Screen::Chat && !self.has_dialog() && !self.terminal_focused();
        self.selected().filter(|_| shown).map(str::to_owned)
    }

    /// A thread of the list, or the open one, which may not be in it yet.
    pub(crate) fn known(&self, id: &str) -> Option<&Conversation> {
        let open = || self.chat.as_ref().map(|chat| &chat.conversation);
        self.sidebar
            .conversation(id)
            .or_else(|| open().filter(|conversation| conversation.id == id))
    }

    /// Whether `id` works or waits for me, so it can be neither settled nor deleted.
    pub(crate) fn is_pending(&self, id: &str) -> bool {
        self.known(id)
            .is_some_and(|conversation| self.thread_activity(conversation).is_pending())
    }

    pub(crate) fn place_of(&self, id: &str) -> Option<Place> {
        Some(self.organized.place(self.known(id)?))
    }

    /// Settles `ids` but those that work or wait for me. Their results count as seen.
    fn settle(&mut self, ids: &[String]) -> Option<Task<Message>> {
        let before = ids.iter().filter_map(|id| Some((id.clone(), self.place_of(id)?)));
        let before: Vec<_> = before
            .filter(|(id, place)| place.settled.is_none() && !self.is_pending(id))
            .collect();
        if before.is_empty() {
            return None;
        }
        let settled = Place {
            pinned: None,
            settled: Some(SystemTime::now()),
        };
        // talo-core has no result for a settled thread, so nothing else says that it was seen.
        let stored = self.move_all(before.iter().map(|(id, _)| (id.clone(), settled)), false);
        let undo = before.into_iter().map(|(id, before)| {
            let unseen = self.attention.take_unseen(&id);
            Undo { id, before, unseen }
        });
        self.organized.undo = undo.collect();
        self.organized.settled += 1;
        let count = self.organized.settled;
        let ended = Task::perform(off_thread(|| std::thread::sleep(UNDO_FOR)), move |_| {
            Message::Organize(Event::UndoEnded(count))
        });
        Some(Task::batch(stored.into_iter().chain([ended])))
    }

    /// Takes `id` out of `Settled`, if it is there; what it had was seen.
    pub(crate) fn put_back(&mut self, id: &str) -> Option<Task<Message>> {
        self.place_of(id)?.settled?;
        self.move_to(id, Place::default(), true)
    }

    fn pin(&mut self, id: &str) -> Option<Task<Message>> {
        let place = self.place_of(id)?;
        if place.pinned.is_some() {
            return None;
        }
        let pinned = Place {
            pinned: Some(SystemTime::now()),
            settled: None,
        };
        self.move_to(id, pinned, place.settled.is_some())
    }

    fn unpin(&mut self, id: &str) -> Option<Task<Message>> {
        self.place_of(id)?.pinned?;
        self.move_to(id, Place::default(), false)
    }

    /// An agent that asks for something puts its thread back in sight.
    pub(crate) fn put_back_if_asked(&mut self, message: &Message) -> Option<Task<Message>> {
        let Message::Agent(notification) = message else {
            return None;
        };
        let asks = matches!(
            notification.event,
            AgentEvent::Approval { .. }
                | AgentEvent::Question { .. }
                | AgentEvent::Attention { .. }
        );
        self.put_back(asks.then_some(notification.conversation_id.as_str())?)
    }

    /// Puts `id` in `place` and stores it. `seen`: the results it has until now were seen.
    fn move_to(&mut self, id: &str, place: Place, seen: bool) -> Option<Task<Message>> {
        self.move_all([(id.to_owned(), place)], seen)
    }

    /// The same with several, stored together.
    fn move_all(
        &mut self,
        places: impl IntoIterator<Item = (String, Place)>,
        seen: bool,
    ) -> Option<Task<Message>> {
        let organized = &mut self.organized;
        for (id, place) in places {
            organized.undo.retain(|undo| undo.id != id);
            let seen_until = organized.unsaved.entry(id.clone()).or_default();
            if seen {
                *seen_until = Some(SystemTime::now());
            }
            organized.places.insert(id, place);
        }
        self.store_places()
    }

    /// Stores where the moved threads are, unless a write is running: then it goes after it.
    fn store_places(&mut self) -> Option<Task<Message>> {
        let organized = &mut self.organized;
        if organized.storing || organized.unsaved.is_empty() {
            return None;
        }
        let core = self.core.clone()?;
        organized.storing = true;
        let placements = std::mem::take(&mut organized.unsaved)
            .into_iter()
            .map(|(id, seen_until)| {
                let place = organized.places.get(&id).copied().unwrap_or_default();
                let placement = Placement {
                    pinned_at: place.pinned,
                    settled_at: place.settled,
                    seen_until,
                };
                (id, placement)
            })
            .collect();
        Some(Task::perform(store(core, placements), |result| {
            Message::Organize(Event::Stored(result))
        }))
    }

    /// `Settled "<title>"` with `Undo`, under the top bar of the chat.
    pub(crate) fn undo_view(&self) -> Element<'_, Message> {
        let p = self.palette;
        let Some(notice) = self.settled_notice() else {
            return space().into();
        };
        let undo = button(text(UNDO).size(12))
            .padding([4, 10])
            .style(styles::outline(p))
            .on_press(Message::Organize(Event::Undo));
        let notice = row![text(notice).size(12), undo].spacing(16).align_y(Center);
        let notice = container(notice)
            .padding([6, 12])
            .style(styles::settings_card(p));
        container(notice)
            .center_x(Fill)
            .padding(Padding::from([0, 24]).top(TOP_BAR + 4.0))
            .into()
    }
}

/// Stores every placement, also after one that fails; the first error. A thread that is gone has
/// nothing to store.
async fn store(core: Core, placements: Vec<(String, Placement)>) -> Result<(), String> {
    let mut stored = Ok(());
    for (id, placement) in placements {
        if let Err(error) = core.place_conversation(id, placement).await
            && error.kind != "not_found"
        {
            stored = stored.and(Err(error.to_string()));
        }
    }
    stored
}
