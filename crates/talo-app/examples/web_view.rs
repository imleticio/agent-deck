//! The pages of the browser with the system's WebKit: what no test without a window can check. It opens no
//! window on screen, goes only to a server of its own on this computer, and ends by itself:
//! `cargo run -p talo-app --example web_view`.

#[cfg(target_os = "macos")]
fn main() {
    macos::run();
}

#[cfg(not(target_os = "macos"))]
fn main() {}

#[cfg(target_os = "macos")]
mod macos {
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;
    use std::pin::Pin;
    use std::time::{Duration, Instant};

    use iced::Rectangle;
    use iced::futures::{FutureExt, Stream, StreamExt};
    use objc2::rc::{Retained, Weak, autoreleasepool};
    use objc2::{MainThreadMarker, MainThreadOnly};
    use objc2_app_kit::{
        NSApplication, NSApplicationActivationPolicy, NSBackingStoreType, NSEvent, NSEventModifierFlags,
        NSEventType, NSView, NSWindow, NSWindowStyleMask,
    };
    use objc2_foundation::{NSDate, NSDefaultRunLoopMode, NSPoint, NSRect, NSRunLoop, NSSize, NSString};
    use talo_app::side_panel::browser::Event;
    use talo_app::web_view::{Order, Place, Report, Shortcut, State, obey_in, told};
    use talo_app::{Message, menu};

    const TAB: u64 = 7;

    /// The pages of the server, by path.
    fn page(path: &str) -> (&'static str, String) {
        let html = |title: &str, body: &str| {
            let html = format!(
                "<!doctype html><title>{title}</title><body style='background:rgb(255,0,0)'>{body}</body>"
            );
            ("Content-Type: text/html", html)
        };
        match path {
            "/one" => html("One", "<h1 id=part>One</h1>"),
            "/next" => html(
                "Next",
                "<script>if (!sessionStorage.gone) { sessionStorage.gone = 1; \
                 setTimeout(() => location = '/two', 50) }</script>",
            ),
            "/two" => html("Two", ""),
            "/later" => html("Later", "<script>setTimeout(() => location = '/file', 700)</script>"),
            "/link" => {
                html("Link", "<a href='/two' target=_blank style='position:fixed;inset:0'>Two</a>")
            }
            "/bad" => html(
                "Bad",
                "<script>setTimeout(() => location = 'file:///etc/hosts', 20);\
                 setTimeout(() => location = 'mailto:nobody@example.com', 60);\
                 setTimeout(() => location = '/file', 100);\
                 setTimeout(() => document.title = 'Still here', 400)</script>",
            ),
            "/ask" => html(
                "Ask",
                "<script>setTimeout(() => { alert('hello'); \
                 document.title = `${confirm('sure?')} ${prompt('name?')}` }, 50)</script>",
            ),
            // A frame, and an address of another site that never answers.
            "/frame" => html(
                "Frame",
                "<iframe srcdoc=\"<script>setTimeout(() => open('/two'), 20)</script>\"></iframe>\
                 <script>setTimeout(() => document.title = 'Still framed', 500)</script>",
            ),
            "/away" => html(
                "Away",
                "<script>setTimeout(() => location = `http://127.0.0.1:${location.port}/hang`, 20);\
                 setTimeout(() => document.title = 'Still here too', 500)</script>",
            ),
            "/file" => ("Content-Disposition: attachment; filename=a.txt", "a".into()),
            _ => html("Nothing", ""),
        }
    }

    fn serve(server: TcpListener) {
        for stream in server.incoming().flatten() {
            std::thread::spawn(move || {
                let mut lines = BufReader::new(&stream).lines().map_while(Result::ok);
                let first = lines.next().unwrap_or_default();
                lines.take_while(|line| !line.is_empty()).for_each(drop);
                let path = first.split(' ').nth(1).unwrap_or("/");
                if path == "/hang" {
                    std::thread::sleep(Duration::from_secs(60));
                }
                let (header, body) = page(path);
                let length = body.len();
                let _ = write!(
                    &stream,
                    "HTTP/1.1 200 OK\r\n{header}\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n{body}"
                );
            });
        }
    }

    struct Browser {
        content: Retained<NSView>,
        told: Pin<Box<dyn Stream<Item = Message>>>,
        chosen: Pin<Box<dyn Stream<Item = Message>>>,
        state: State,
        request: u64,
    }

    impl Browser {
        fn order(&self, order: Order) {
            obey_in(&self.content, vec![order]);
        }

        fn load(&mut self, url: &str) {
            self.request += 1;
            self.order(Order::Load { tab: TAB, request: self.request, url: url.into() });
        }

        /// Lets the page work until something it says is what is waited for.
        fn until<T>(&mut self, what: &str, mut is_it: impl FnMut(&State, Option<&Message>) -> Option<T>) -> T {
            let start = Instant::now();
            loop {
                while let Some(message) = self.told.next().now_or_never().flatten() {
                    if let Message::Browser(Event::Told { tab, request, report }) = &message {
                        assert_eq!(*tab, TAB);
                        if *request < self.request {
                            // Late, as the app sees it.
                            continue;
                        }
                        if let Report::State(state) = report {
                            self.state = state.clone();
                        }
                    }
                    if let Some(found) = is_it(&self.state, Some(&message)) {
                        return found;
                    }
                }
                if let Some(found) = is_it(&self.state, None) {
                    return found;
                }
                assert!(start.elapsed() < Duration::from_secs(30), "{what}: {:?}", self.state);
                autoreleasepool(|_| {
                    let soon = NSDate::dateWithTimeIntervalSinceNow(0.02);
                    // SAFETY: a constant.
                    NSRunLoop::currentRunLoop().runMode_beforeDate(unsafe { NSDefaultRunLoopMode }, &soon);
                });
            }
        }

        fn titled(&mut self, title: &str) {
            self.until(title, |state, _| (state.title == title && !state.loading).then_some(()));
            println!("ok: {title}");
        }

        fn failed(&mut self) -> String {
            self.until("a failure", |_, message| match message {
                Some(Message::Browser(Event::Told { report: Report::Failed { reason, .. }, .. })) => {
                    Some(reason.clone())
                }
                _ => None,
            })
        }

        fn frame(&self) -> Retained<NSView> {
            self.content.subviews().objectAtIndex(0)
        }

        fn view(&self) -> Retained<NSView> {
            self.frame().subviews().objectAtIndex(0)
        }

        fn press(&self, letter: &str, modifiers: NSEventModifierFlags) -> bool {
            let text = NSString::from_str(letter);
            let event = NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
                NSEventType::KeyDown, NSPoint::ZERO, modifiers, 0.0, 0, None, &text, &text, false, 0,
            )
            .unwrap();
            self.content.window().unwrap().performKeyEquivalent(&event)
        }

        fn click(&self, at: NSPoint) {
            let window = self.content.window().unwrap();
            for kind in [NSEventType::LeftMouseDown, NSEventType::LeftMouseUp] {
                let event = NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
                    kind, at, NSEventModifierFlags::empty(), 0.0, window.windowNumber(), None, 0, 1, 1.0,
                )
                .unwrap();
                let view = self.view();
                match kind {
                    NSEventType::LeftMouseDown => view.mouseDown(&event),
                    _ => view.mouseUp(&event),
                }
            }
        }
    }

    pub fn run() {
        // What WebKit keeps goes to a folder of its own.
        let home = tempfile::tempdir().unwrap();
        // SAFETY: nothing else runs in this process yet.
        unsafe { std::env::set_var("CFFIXED_USER_HOME", home.path()) };
        let main_thread = MainThreadMarker::new().unwrap();
        let app = NSApplication::sharedApplication(main_thread);
        app.setActivationPolicy(NSApplicationActivationPolicy::Prohibited);
        menu::install().unwrap();
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = server.local_addr().unwrap().port();
        std::thread::spawn(move || serve(server));
        let url = |path: &str| format!("http://localhost:{port}{path}");

        let size = NSRect::new(NSPoint::ZERO, NSSize::new(900.0, 700.0));
        // SAFETY: it is never closed, so AppKit does not free it by itself.
        let window = unsafe {
            NSWindow::initWithContentRect_styleMask_backing_defer(
                NSWindow::alloc(main_thread),
                size,
                NSWindowStyleMask::Titled,
                NSBackingStoreType::Buffered,
                false,
            )
        };
        let mut browser = Browser {
            content: window.contentView().unwrap(),
            told: Box::pin(told()),
            chosen: Box::pin(menu::chosen()),
            state: State::default(),
            request: 0,
        };

        browser.load(&url("/one"));
        browser.until("it commits", |_, message| {
            matches!(message, Some(Message::Browser(Event::Told { report: Report::Committed, .. }))).then_some(())
        });
        browser.titled("One");
        assert_eq!(browser.state.url, Some(url("/one")));
        assert!(!browser.state.back && !browser.state.forward);
        browser.until("the color of the page", |state, _| {
            state.background.filter(|color| color.r > 0.99 && color.g < 0.01)
        });
        browser.load(&url("/one#part"));
        let part = Some(url("/one#part"));
        browser.until("a part of the page", |state, _| (state.url == part && !state.loading).then_some(()));

        // Hidden until it is told where to go, from the top.
        assert!(browser.frame().isHidden());
        let bounds = Rectangle { x: 400.0, y: 100.0, width: 500.0, height: 600.0 };
        let place = Place { tab: TAB, bounds, stretches: false, seen: true };
        browser.order(Order::Show(Some(place)));
        let frame = browser.frame();
        assert!(!frame.isHidden());
        assert_eq!(frame.frame(), NSRect::new(point(400.0, 0.0), NSSize::new(500.0, 600.0)));
        assert_eq!(browser.view().frame().size, frame.frame().size, "the page goes with its frame");
        let hit = |x| browser.content.hitTest(point(x, 300.0)).unwrap();
        assert!(!hit(402.0).isDescendantOf(&frame), "the edge is the panel's");
        assert!(hit(420.0).isDescendantOf(&frame));
        println!("ok: its place");

        browser.load(&url("/next"));
        browser.titled("Two");
        assert!(browser.state.back && !browser.state.forward);
        browser.request += 1;
        browser.order(Order::Back { tab: TAB, request: browser.request });
        browser.titled("Next");
        assert!(browser.state.forward);
        browser.request += 1;
        browser.order(Order::Forward { tab: TAB, request: browser.request });
        browser.titled("Two");
        browser.load(&url("/link"));
        browser.titled("Link");
        browser.click(point(650.0, 300.0));
        browser.titled("Two");
        assert_eq!(browser.content.subviews().count(), 1, "in the same view");

        browser.load(&url("/bad"));
        browser.titled("Still here");
        assert_eq!(browser.state.url, Some(url("/bad")), "nothing took it away");

        browser.load(&url("/frame"));
        browser.titled("Still framed");
        assert_eq!(browser.state.url, Some(url("/frame")), "a frame does not take the page away");

        browser.load(&url("/away"));
        let away = url("/away");
        browser.until("the address of what is seen", |state, _| {
            let other = state.url.as_deref().is_some_and(|url| url.contains("127.0.0.1"));
            assert!(!other, "it is not there yet");
            (state.title == "Still here too" && state.loading && state.url.as_ref() == Some(&away)).then_some(())
        });
        println!("ok: its own address");

        // What was asked for and does not come leaves the page, and says so.
        let ended = |wanted: Option<&'static str>| {
            move |_: &State, message: Option<&Message>| match message {
                Some(Message::Browser(Event::Told { report: Report::Ended(why), .. })) => {
                    assert_eq!(why.is_some(), wanted.is_some());
                    assert!(why.iter().all(|why| why.contains(wanted.unwrap())), "{why:?}");
                    Some(())
                }
                _ => None,
            }
        };
        browser.load(&url("/one"));
        browser.titled("One");
        browser.load(&url("/file"));
        browser.until("a download over a page", ended(Some("is a download")));
        browser.load(&url("/two"));
        browser.titled("Two");
        browser.load(&url("/later"));
        browser.titled("Later");
        browser.load(&url("/hang"));
        browser.until("the page went elsewhere", ended(None));
        println!("ok: what does not come");

        // The keys go to the app, then to the browser, only while the page has the keyboard.
        let command = NSEventModifierFlags::Command;
        window.makeFirstResponder(Some(&browser.content));
        while browser.told.next().now_or_never().flatten().is_some() {}
        assert!(!browser.press("l", command), "it does not have the keyboard");
        assert!(window.makeFirstResponder(Some(&browser.view())));
        let is = |wanted: Report| {
            move |_: &State, message: Option<&Message>| match message {
                Some(Message::Browser(Event::Told { report, .. })) if *report == wanted => Some(()),
                _ => None,
            }
        };
        browser.until("the keyboard", is(Report::Keyboard(true)));
        assert!(browser.press("l", command));
        browser.until("Cmd+L", is(Report::Shortcut(Shortcut::Address)));
        assert!(browser.press("d", command));
        browser.until("Cmd+D", |_, message| matches!(message, Some(Message::SidePanel(_))).then_some(()));
        assert!(browser.press("j", command));
        let chosen = browser.chosen.next().now_or_never().flatten();
        assert!(matches!(chosen, Some(Message::ToggleTerminal)), "{chosen:?}");
        assert!(browser.press("a", command), "it selects all of the page");
        browser.order(Order::Show(None));
        assert!(browser.frame().isHidden());
        browser.until("the keyboard left", is(Report::Keyboard(false)));
        println!("ok: the keyboard");

        // Hidden, it asks nothing on the window.
        browser.load(&url("/ask"));
        browser.titled("false null");
        assert!(window.attachedSheet().is_none());

        let free = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        browser.load(&format!("http://localhost:{free}/"));
        assert_eq!(browser.failed(), format!("localhost:{free} refused to connect"));
        println!("ok: refused");

        browser.order(Order::Close(TAB));
        assert_eq!(browser.content.subviews().count(), 0);
        browser.load(&url("/file"));
        let reason = browser.failed();
        assert!(reason.contains("is a download"), "{reason}");
        browser.order(Order::Close(TAB));
        println!("ok: a download");

        let view = autoreleasepool(|_| {
            browser.load(&url("/one"));
            browser.titled("One");
            browser.order(Order::Show(Some(place)));
            window.makeFirstResponder(Some(&browser.view()));
            let view = Weak::from_retained(&browser.view());
            browser.order(Order::Close(TAB));
            view
        });
        let start = Instant::now();
        while view.load().is_some() {
            assert!(start.elapsed() < Duration::from_secs(10), "a closed page is freed");
            autoreleasepool(|_| {
                NSRunLoop::currentRunLoop().runUntilDate(&NSDate::dateWithTimeIntervalSinceNow(0.05));
            });
        }
        println!("ok: freed");
    }

    fn point(x: f64, y: f64) -> NSPoint {
        NSPoint::new(x, y)
    }
}
