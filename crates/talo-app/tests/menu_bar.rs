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
    use iced::futures::{FutureExt, Stream, StreamExt};
    use objc2::MainThreadMarker;
    use objc2_app_kit::{
        NSApplication, NSApplicationActivationPolicy, NSEvent, NSEventMask, NSEventModifierFlags,
        NSEventType, NSMenu,
    };
    use objc2_foundation::{NSDate, NSDefaultRunLoopMode, NSPoint, NSString};
    use talo_app::menu::{self, MENUS};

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

        for (letter, message) in [
            (",", "ToggleSettings"),
            ("n", "NewConversation"),
            ("b", "ToggleSidebar"),
            ("j", "ToggleTerminal"),
            ("q", "QuitRequested"),
        ] {
            press(&app, letter, false);
            assert_eq!(told(&mut chosen), [message], "Cmd+{letter}");
            press(&app, letter, true);
            press(&app, letter, true);
            assert!(told(&mut chosen).is_empty(), "Cmd+{letter} held");
        }
        // Not in the menu: it is left to the window.
        press(&app, "k", false);
        assert!(told(&mut chosen).is_empty());
    }
}
