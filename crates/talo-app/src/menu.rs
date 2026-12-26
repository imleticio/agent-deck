//! The menu bar (HU #37 CA5), in place of the one winit puts, whose `Quit` ends the process at once.
//!
//! AppKit gives a key press to the menu first: one that is in it never gets to the window. So its
//! shortcuts are not seen by [`crate::shortcut`] nor by a focused terminal or text field, and act
//! once. What each one does is up to [`App::update`](crate::App::update), as with its button.

use std::sync::{Mutex, PoisonError};

use iced::futures::Stream;
use iced::futures::channel::mpsc;

use crate::{Message, TITLE, projects, side_panel};

/// The version `About Talo` shows.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Item {
    About,
    Settings,
    Hide,
    HideOthers,
    ShowAll,
    Quit,
    NewThread,
    AddProject,
    CloseWindow,
    ToggleSidebar,
    ToggleTerminal,
    ToggleSidePanel,
    Minimize,
    Zoom,
}

/// A menu's title and its items; `None` is a line between them.
pub type Menu = (&'static str, &'static [Option<Item>]);

pub const MENUS: [Menu; 4] = [
    (
        TITLE,
        &[
            Some(Item::About),
            None,
            Some(Item::Settings),
            None,
            Some(Item::Hide),
            Some(Item::HideOthers),
            Some(Item::ShowAll),
            None,
            Some(Item::Quit),
        ],
    ),
    (
        "File",
        &[
            Some(Item::NewThread),
            Some(Item::AddProject),
            Some(Item::CloseWindow),
        ],
    ),
    (
        "View",
        &[
            Some(Item::ToggleSidebar),
            Some(Item::ToggleTerminal),
            Some(Item::ToggleSidePanel),
        ],
    ),
    ("Window", &[Some(Item::Minimize), Some(Item::Zoom)]),
];

/// A letter with Cmd, and with Option if `option`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Key {
    pub letter: &'static str,
    pub option: bool,
}

impl Item {
    pub fn label(self) -> &'static str {
        match self {
            Self::About => "About Talo",
            Self::Settings => "Settings…",
            Self::Hide => "Hide Talo",
            Self::HideOthers => "Hide Others",
            Self::ShowAll => "Show All",
            Self::Quit => "Quit Talo",
            Self::NewThread => "New Thread",
            Self::AddProject => "Add Project…",
            Self::CloseWindow => "Close Window",
            Self::ToggleSidebar => "Toggle Sidebar",
            Self::ToggleTerminal => "Toggle Terminal",
            Self::ToggleSidePanel => "Toggle Side Panel",
            Self::Minimize => "Minimize",
            Self::Zoom => "Zoom",
        }
    }

    pub fn key(self) -> Option<Key> {
        let letter = match self {
            Self::Settings => ",",
            // Option too: macOS's own, and winit's menu had it.
            Self::Hide | Self::HideOthers => "h",
            Self::Quit => "q",
            Self::NewThread => "n",
            Self::AddProject => "o",
            Self::ToggleSidebar | Self::ToggleSidePanel => "b",
            Self::ToggleTerminal => "j",
            Self::Minimize => "m",
            Self::About | Self::ShowAll | Self::CloseWindow | Self::Zoom => return None,
        };
        Some(Key {
            letter,
            option: matches!(self, Self::HideOthers | Self::ToggleSidePanel),
        })
    }

    /// What the app is told; `None`: AppKit does it. `Close Window` is one of these: it presses
    /// the window's button.
    pub fn message(self) -> Option<Message> {
        match self {
            Self::Settings => Some(Message::ToggleSettings),
            Self::Quit => Some(Message::QuitRequested),
            Self::NewThread => Some(Message::NewConversation),
            Self::AddProject => Some(Message::Projects(projects::Event::Add)),
            Self::ToggleSidebar => Some(Message::ToggleSidebar),
            Self::ToggleTerminal => Some(Message::ToggleTerminal),
            Self::ToggleSidePanel => Some(Message::SidePanel(side_panel::Event::Toggle)),
            _ => None,
        }
    }
}

static CHOSEN: Mutex<Option<mpsc::UnboundedSender<Message>>> = Mutex::new(None);

/// The message of each item chosen, by click or by key.
pub fn chosen() -> impl Stream<Item = Message> {
    let (sender, chosen) = mpsc::unbounded();
    *CHOSEN.lock().unwrap_or_else(PoisonError::into_inner) = Some(sender);
    chosen
}

/// Whether the app was told.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn tell(message: Message) -> bool {
    let chosen = CHOSEN.lock().unwrap_or_else(PoisonError::into_inner);
    chosen
        .as_ref()
        .is_some_and(|chosen| chosen.unbounded_send(message).is_ok())
}

/// Puts the menu bar in, or says why it could not; winit's stays then. Runs on the main thread
/// (iced's `window::run`), once winit has put its own. Idempotent.
#[cfg(target_os = "macos")]
pub fn install() -> Result<(), String> {
    macos::install()
}

#[cfg(not(target_os = "macos"))]
pub fn install() -> Result<(), String> {
    Ok(())
}

#[cfg(target_os = "macos")]
mod macos {
    use std::cell::OnceCell;

    use objc2::rc::Retained;
    use objc2::runtime::{AnyObject, NSObject, Sel};
    use objc2::{ClassType, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
    use objc2_app_kit::{
        NSAboutPanelOptionApplicationName, NSAboutPanelOptionApplicationVersion,
        NSAboutPanelOptionVersion, NSApplication, NSEventModifierFlags, NSEventType, NSMenu,
        NSMenuItem, NSSavePanel, NSWindow,
    };
    use objc2_foundation::{NSDictionary, NSObjectProtocol, NSString};

    use super::{Item, MENUS, VERSION, tell};
    use crate::{Message, TITLE, terminals};

    thread_local! {
        /// Items do not keep their target alive.
        static TARGET: OnceCell<Retained<Target>> = const { OnceCell::new() };
    }

    define_class!(
        // SAFETY: NSObject has no rules for its subclasses, and there is no `Drop`.
        #[unsafe(super(NSObject))]
        #[thread_kind = MainThreadOnly]
        #[name = "AgentDeckMenuTarget"]
        struct Target;

        impl Target {
            #[unsafe(method(agentDeckChoose:))]
            fn choose(&self, chosen: &NSMenuItem) {
                if let Some(item) = item_of(chosen) {
                    choose(self.mtm(), item);
                }
            }

            /// AppKit asks it before an item shows and before its key acts.
            #[unsafe(method(validateMenuItem:))]
            fn validate(&self, item: &NSMenuItem) -> bool {
                // While a file dialog has the keyboard, the window's shortcuts are not for it.
                let dialog = NSApplication::sharedApplication(self.mtm())
                    .keyWindow()
                    .is_some_and(|window| is_file_dialog(&window));
                !dialog || matches!(item_of(item), Some(Item::About | Item::Quit))
            }
        }

        // SAFETY: no more than what NSObject does.
        unsafe impl NSObjectProtocol for Target {}
    );

    impl Target {
        fn new(main_thread: MainThreadMarker) -> Retained<Self> {
            let this = Self::alloc(main_thread).set_ivars(());
            // SAFETY: NSObject's `init`.
            unsafe { msg_send![super(this), init] }
        }
    }

    fn items() -> impl Iterator<Item = Item> {
        MENUS
            .iter()
            .flat_map(|(_, items)| *items)
            .flatten()
            .copied()
    }

    /// To open or to save, or what it asks over itself (`Go to Folder`). Other panels, as the one of
    /// `About Talo`, are not.
    fn is_file_dialog(window: &NSWindow) -> bool {
        // The one to open is a kind of the one to save.
        window.isKindOfClass(NSSavePanel::class())
            || window
                .sheetParent()
                .is_some_and(|parent| is_file_dialog(&parent))
    }

    /// The item with the tag that [`entry`] gave it.
    fn item_of(item: &NSMenuItem) -> Option<Item> {
        items().nth(usize::try_from(item.tag()).ok()?)
    }

    fn choose(main_thread: MainThreadMarker, item: Item) {
        let app = NSApplication::sharedApplication(main_thread);
        // Held, a key repeats: each press acts once.
        if app
            .currentEvent()
            .is_some_and(|event| event.r#type() == NSEventType::KeyDown && event.isARepeat())
        {
            return;
        }
        let Some(message) = item.message() else {
            if item == Item::About {
                about(&app);
            }
            return;
        };
        if item == Item::Quit {
            // Nobody listens: better to quit than to be impossible to quit.
            if !tell(message) {
                app.terminate(None);
            }
            return;
        }
        // What it does would not be seen.
        for window in app.windows() {
            if window.isMiniaturized() {
                window.deminiaturize(None);
            }
        }
        // Its key is for a terminal under the chat that has the keyboard, a click never is.
        let by_key = app.currentEvent().is_some_and(|event| event.r#type() == NSEventType::KeyDown);
        if item == Item::NewThread && !by_key {
            tell(Message::Terminals(terminals::Event::Leave));
        }
        tell(message);
    }

    /// The version comes from here and not from the bundle: `cargo run` has none.
    fn about(app: &NSApplication) {
        // SAFETY: AppKit's constants.
        let keys = unsafe {
            [
                NSAboutPanelOptionApplicationName,
                NSAboutPanelOptionApplicationVersion,
                NSAboutPanelOptionVersion,
            ]
        };
        // The last one is the build number, which would repeat the version.
        let values = [TITLE, VERSION, ""].map(NSString::from_str);
        let values = values.each_ref().map(|value| -> &AnyObject { value });
        let options = NSDictionary::from_slices(&keys, &values);
        // SAFETY: the three options are strings.
        unsafe { app.orderFrontStandardAboutPanelWithOptions(&options) };
    }

    pub(super) fn install() -> Result<(), String> {
        let main_thread = MainThreadMarker::new().ok_or("not on the main thread")?;
        TARGET.with(|target| {
            if target.get().is_some() {
                return;
            }
            let target = target.get_or_init(|| Target::new(main_thread));
            let bar = NSMenu::new(main_thread);
            let mut tag = 0;
            for (title, items) in MENUS {
                let menu =
                    NSMenu::initWithTitle(NSMenu::alloc(main_thread), &NSString::from_str(title));
                for item in items {
                    let entry = match item {
                        Some(item) => {
                            tag += 1;
                            entry(main_thread, target, *item, tag - 1)
                        }
                        None => NSMenuItem::separatorItem(main_thread),
                    };
                    menu.addItem(&entry);
                }
                let holder = NSMenuItem::new(main_thread);
                holder.setSubmenu(Some(&menu));
                bar.addItem(&holder);
            }
            NSApplication::sharedApplication(main_thread).setMainMenu(Some(&bar));
        });
        Ok(())
    }

    fn entry(
        main_thread: MainThreadMarker,
        target: &Target,
        item: Item,
        tag: isize,
    ) -> Retained<NSMenuItem> {
        // Without a target, it goes to the window in front or to the app.
        let system: Option<Sel> = match item {
            Item::Hide => Some(sel!(hide:)),
            Item::HideOthers => Some(sel!(hideOtherApplications:)),
            Item::ShowAll => Some(sel!(unhideAllApplications:)),
            Item::CloseWindow => Some(sel!(performClose:)),
            Item::Minimize => Some(sel!(performMiniaturize:)),
            Item::Zoom => Some(sel!(performZoom:)),
            _ => None,
        };
        let key = item.key();
        // SAFETY: the selectors are AppKit's own, or `Target`'s, and take the sender.
        let entry = unsafe {
            NSMenuItem::initWithTitle_action_keyEquivalent(
                NSMenuItem::alloc(main_thread),
                &NSString::from_str(item.label()),
                Some(system.unwrap_or(sel!(agentDeckChoose:))),
                &NSString::from_str(key.map_or("", |key| key.letter)),
            )
        };
        if key.is_some_and(|key| key.option) {
            entry.setKeyEquivalentModifierMask(
                NSEventModifierFlags::Command | NSEventModifierFlags::Option,
            );
        }
        if system.is_none() {
            entry.setTag(tag);
            // SAFETY: `Target` has the method, and it is never freed.
            unsafe { entry.setTarget(Some(target)) };
        }
        entry
    }
}
