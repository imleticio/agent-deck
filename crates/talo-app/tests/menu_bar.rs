//! HU #37 CA5: the real menu bar, with key presses that go through AppKit. It has its own `main`:
//! AppKit only works on the main thread, and the test harness runs tests on others. No window opens
//! and the app is not brought to the front.

#[cfg(target_os = "macos")]
fn main() {
    macos::ca5_each_press_in_the_menu_acts_once();
    println!("test ca5_each_press_in_the_menu_acts_once ... ok");
}

#[cfg(not(target_os = "macos"))]
fn main() {}

#[cfg(target_os = "macos")]
mod macos {
    use std::cell::RefCell;

    use iced::futures::{FutureExt, Stream, StreamExt};
    use objc2::rc::Retained;
    use objc2::{ClassType, MainThreadMarker, MainThreadOnly, define_class, msg_send};
    use objc2_app_kit::{
        NSApplication, NSApplicationActivationPolicy, NSEvent, NSEventMask, NSEventModifierFlags,
        NSEventType, NSMenu, NSOpenPanel, NSPanel, NSWindow,
    };
    use objc2_foundation::{NSDate, NSDefaultRunLoopMode, NSPoint, NSString};
    use talo_app::menu::{self, MENUS};

    const KEYS: [(&str, &str); 5] = [
        (",", "ToggleSettings"),
        ("n", "NewConversation"),
        ("b", "ToggleSidebar"),
        ("j", "ToggleTerminal"),
        ("q", "QuitRequested"),
    ];

    thread_local! {
        static IN_FRONT: RefCell<Option<Retained<NSWindow>>> = const { RefCell::new(None) };
    }

    /// The app is in the background and has no window with the keyboard: it is told that this is it.
    fn in_front(window: Retained<NSWindow>) {
        IN_FRONT.set(Some(window));
    }

    define_class!(
        // SAFETY: only this method changes, and there is no `Drop`.
        #[unsafe(super(NSApplication))]
        #[thread_kind = MainThreadOnly]
        #[name = "AgentDeckTestApplication"]
        struct Application;

        impl Application {
            #[unsafe(method_id(keyWindow))]
            fn key_window(&self) -> Option<Retained<NSWindow>> {
                IN_FRONT.with_borrow(Clone::clone)
            }
        }
    );

    /// Cmd+`letter`, through the app's queue of events as a real one.
    fn press(app: &NSApplication, letter: &str, repeat: bool) {
        let text = NSString::from_str(letter);
        let event = NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
            NSEventType::KeyDown,
            NSPoint::new(0.0, 0.0),
            NSEventModifierFlags::Command,
            0.0,
            0,
            None,
            &text,
            &text,
            repeat,
            0,
        )
        .unwrap();
        app.postEvent_atStart(&event, true);
        let next = app
            .nextEventMatchingMask_untilDate_inMode_dequeue(
                NSEventMask::KeyDown,
                Some(&NSDate::distantFuture()),
                // SAFETY: a constant.
                unsafe { NSDefaultRunLoopMode },
                true,
            )
            .unwrap();
        app.sendEvent(&next);
    }

    fn told(chosen: &mut (impl Stream<Item = talo_app::Message> + Unpin)) -> Vec<String> {
        let next = || chosen.next().now_or_never().flatten();
        std::iter::from_fn(next)
            .map(|message| format!("{message:?}"))
            .collect()
    }

    fn titles(menu: &NSMenu) -> Vec<String> {
        let items = menu.itemArray();
        items.iter().map(|item| item.title().to_string()).collect()
    }

    pub fn ca5_each_press_in_the_menu_acts_once() {
        let main_thread = MainThreadMarker::new().unwrap();
        // The first call makes the app, of the class it is called on.
        // SAFETY: AppKit's own method, with its type.
        let _: Retained<NSApplication> =
            unsafe { msg_send![Application::class(), sharedApplication] };
        let app = NSApplication::sharedApplication(main_thread);
        app.setActivationPolicy(NSApplicationActivationPolicy::Prohibited);
        let mut chosen = menu::chosen();
        menu::install().unwrap();
        let bar = app.mainMenu().unwrap();
        // A second window opening does not put another one in.
        menu::install().unwrap();
        assert_eq!(app.mainMenu().unwrap(), bar);

        assert_eq!(bar.numberOfItems(), 4);
        for (at, (title, items)) in MENUS.iter().enumerate() {
            let menu = bar.itemAtIndex(at as isize).unwrap().submenu().unwrap();
            assert_eq!(menu.title().to_string(), *title);
            let expected: Vec<&str> = items
                .iter()
                .map(|item| item.map_or("", |item| item.label()))
                .collect();
            assert_eq!(titles(&menu), expected);
        }

        for (letter, message) in KEYS {
            press(&app, letter, false);
            assert_eq!(told(&mut chosen), [message], "Cmd+{letter}");
            press(&app, letter, true);
            press(&app, letter, true);
            assert!(told(&mut chosen).is_empty(), "Cmd+{letter} held");
        }
        // Not in the menu: it is left to the window.
        press(&app, "k", false);
        assert!(told(&mut chosen).is_empty());

        // `About agent-deck` opens one of these: the shortcuts are still the app's.
        in_front(NSPanel::new(main_thread).into_super());
        for (letter, message) in KEYS {
            press(&app, letter, false);
            assert_eq!(told(&mut chosen), [message], "Cmd+{letter} with a panel");
        }
        // With a file dialog they are not: only quitting is.
        in_front(
            NSOpenPanel::openPanel(main_thread)
                .into_super()
                .into_super()
                .into_super(),
        );
        for (letter, message) in KEYS {
            press(&app, letter, false);
            let expected = Vec::from_iter((letter == "q").then_some(message));
            assert_eq!(told(&mut chosen), expected, "Cmd+{letter} with a dialog");
        }
    }
}
