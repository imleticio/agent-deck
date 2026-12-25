//! The browser of the side panel (S7): its addresses, what its pages are told and say, and when they can be
//! seen. There is no window, so no WebKit: the tests say what a page would. The servers of this computer
//! come from a fake `lsof`.

mod common;

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::OnceLock;
use std::time::Duration;

use common::boot;
use common::window::Window;
use iced::keyboard::{self, Key, Location, Modifiers, key};
use iced::{Color, Size};
use iced_test::selector::id;
use talo_app::side_panel::browser::{
    ADDRESS, CHOICES, Event, LOCAL_SERVERS, NO_SERVERS, PAGE, RETRY, address, browser_key,
};
use talo_app::side_panel::{Event as Panel, Kind, TabId};
use talo_app::web_view::{Order, Report, Shortcut, State, is_allowed, reason};
use talo_app::{Message, choices, delete_dialog};
use talo_core::Core;
use talo_core::local_servers::LocalServer;
use tempfile::{TempDir, tempdir};

const SIZE: Size = Size::new(1280.0, 800.0);

/// Two servers listen: `node` in 3000 and `ruby` in 5173.
fn env() {
    static ENV: OnceLock<TempDir> = OnceLock::new();
    ENV.get_or_init(|| {
        let folder = tempdir().unwrap();
        let listing = "p1\\ncnode\\nf3\\nn*:3000\\np2\\ncruby\\nf4\\nn127.0.0.1:5173\\n";
        program(&folder.path().join("lsof"), &format!("printf '{listing}'"));
        let path = format!("{}:/usr/bin:/bin", folder.path().display());
        // SAFETY: set once, before any test of this binary starts a shell or a Core.
        unsafe {
            std::env::set_var("PATH", path);
            std::env::set_var("SHELL", "/bin/sh");
            std::env::set_var("HOME", "/var/empty");
            std::env::remove_var("XDG_CONFIG_HOME");
        }
        folder
    });
}

fn program(file: &Path, script: &str) {
    fs::write(file, format!("#!/bin/sh\n{script}\n")).unwrap();
    fs::set_permissions(file, fs::Permissions::from_mode(0o755)).unwrap();
}

/// Two threads, the first one open. The window has a number, so what the pages are told is kept.
async fn two_threads(data: &Path) -> (Window, String, String) {
    env();
    let core = Core::initialize(data.to_owned()).unwrap();
    let mut ids = Vec::new();
    for title in ["One", "Two"] {
        ids.push(core.create_conversation(None, title.into(), None).await.unwrap().id);
    }
    drop(core);
    let mut window = Window::open(boot(data.to_owned()).await, SIZE).await;
    window.send(Message::WindowOpened(iced::window::Id::unique())).await;
    window.send(Message::Open(ids[0].clone())).await;
    let [one, two] = ids.try_into().unwrap();
    (window, one, two)
}

async fn rest(window: &mut Window) {
    for _ in 0..200 {
        if !window.moves() {
            return;
        }
        window.wait(Duration::from_millis(5)).await;
        tokio::time::sleep(Duration::from_millis(16)).await;
    }
    panic!("it never rests");
}

async fn until_seen(window: &mut Window, words: &str) {
    for _ in 0..300 {
        window.wait(Duration::from_millis(20)).await;
        if window.visible(words).is_some() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("{words} is never seen");
}

async fn open(window: &mut Window) -> TabId {
    window.send(Message::SidePanel(Panel::Open(Kind::Browser))).await;
    rest(window).await;
    window.app.shown_browser().expect("a browser is shown")
}

async fn act(window: &mut Window, event: Event) {
    window.send(Message::Browser(event)).await;
}

/// The page says `report` of the last thing asked for.
async fn told(window: &mut Window, tab: TabId, report: Report) {
    let request = window.app.browser(tab).unwrap().request();
    act(window, Event::Told { tab, request, report }).await;
}

async fn go(window: &mut Window, tab: TabId, typed: &str) {
    act(window, Event::Typed(tab, typed.into())).await;
    act(window, Event::Go(tab)).await;
}

fn page(url: &str, title: &str) -> State {
    State {
        url: Some(url.into()),
        title: title.into(),
        progress: 1.0,
        background: Some(Color::WHITE),
        ..State::default()
    }
}

/// `url` was asked for and is there.
async fn comes(window: &mut Window, tab: TabId, url: &str, title: &str) {
    told(window, tab, Report::Committed).await;
    told(window, tab, Report::State(page(url, title))).await;
    rest(window).await;
}

async fn fails(window: &mut Window, tab: TabId, url: &str, why: &str) {
    told(window, tab, Report::Failed { url: Some(url.into()), reason: why.into(), gone: false }).await;
}

fn pressed(letter: &str, modifiers: Modifiers) -> keyboard::Event {
    keyboard::Event::KeyPressed {
        key: Key::Character(letter.into()),
        modified_key: Key::Character(letter.into()),
        physical_key: key::Physical::Unidentified(key::NativeCode::Unidentified),
        location: Location::Standard,
        modifiers,
        text: Some(letter.into()),
        repeat: false,
    }
}

fn named(named: key::Named) -> keyboard::Event {
    keyboard::Event::KeyPressed {
        key: Key::Named(named),
        modified_key: Key::Named(named),
        physical_key: key::Physical::Unidentified(key::NativeCode::Unidentified),
        location: Location::Standard,
        modifiers: Modifiers::empty(),
        text: None,
        repeat: false,
    }
}

#[test]
fn s7_what_is_written_is_an_address_or_is_searched_for() {
    let goes = |typed: &str| address(typed).expect("something").expect(typed);
    for (typed, url) in [
        ("localhost:3000", "http://localhost:3000/"),
        ("localhost", "http://localhost/"),
        (" 3000 ", "http://localhost:3000/"),
        (":5173", "http://localhost:5173/"),
        ("LOCALHOST:3000/a?b=c#d", "http://localhost:3000/a?b=c#d"),
        ("app.localhost:3000", "http://app.localhost:3000/"),
        ("127.0.0.1:8080/x", "http://127.0.0.1:8080/x"),
        ("192.168.1.4", "http://192.168.1.4/"),
        ("[::1]:3000", "http://[::1]:3000/"),
        ("printer.local", "http://printer.local/"),
        ("devbox:8080", "http://devbox:8080/"),
        ("example.com", "https://example.com/"),
        ("example.com:8443/a b", "https://duckduckgo.com/?q=example.com%3A8443%2Fa+b"),
        ("example.com:8443/a", "https://example.com:8443/a"),
        ("http://example.com", "http://example.com/"),
        ("localhost:3000/login?next=http://localhost:3000/a", "http://localhost:3000/login?next=http://localhost:3000/a"),
        ("example.com/?u=https://foo.com", "https://example.com/?u=https://foo.com"),
        ("HTTPS://example.com/A", "https://example.com/A"),
        ("about:blank", "about:blank"),
        ("rust lifetimes", "https://duckduckgo.com/?q=rust+lifetimes"),
        ("rust", "https://duckduckgo.com/?q=rust"),
        ("error: a&b=c", "https://duckduckgo.com/?q=error%3A+a%26b%3Dc"),
        ("70000", "https://duckduckgo.com/?q=70000"),
        ("me@example.com", "https://duckduckgo.com/?q=me%40example.com"),
        ("wait...", "https://duckduckgo.com/?q=wait..."),
    ] {
        assert_eq!(goes(typed), url, "{typed}");
        assert!(is_allowed(url), "{url}");
    }
    assert!(address("  ").is_none());
    for typed in [
        "file:///etc/hosts",
        "FILE:/etc/hosts",
        "javascript:alert(1)",
        "JavaScript:alert('a b')",
        "data:text/html,hello",
        "blob:http://localhost/1",
        "about:config",
        "mailto:me@example.com",
        "ftp://example.com",
        "vscode://file/x",
        "http://",
    ] {
        assert!(address(typed).unwrap().is_err(), "{typed}");
    }
    for url in ["file:///a", "javascript:1", "data:,a", "about:srcdoc", "httpx://a", "http:a", ""] {
        assert!(!is_allowed(url), "{url}");
    }
}

#[test]
fn s7_an_error_says_what_happened_in_a_few_words() {
    let of = |code| reason(code, "localhost:3000", "The system says so.");
    assert_eq!(of(-1004), "localhost:3000 refused to connect");
    assert_eq!(of(-1003), "localhost:3000 could not be found");
    assert_eq!(of(-1001), "localhost:3000 took too long to respond");
    assert_eq!(of(-1009), "There is no internet connection");
    assert_eq!(of(-1202), "localhost:3000 has no secure connection");
    assert_eq!(of(-1), "The system says so.");
}

#[tokio::test(flavor = "multi_thread")]
async fn s7_an_empty_tab_has_the_keyboard_in_its_address_and_the_local_servers() {
    let data = tempdir().unwrap();
    let (mut window, ..) = two_threads(data.path()).await;
    let tab = open(&mut window).await;
    window.write("localhost:4000").await;
    assert_eq!(window.app.browser(tab).unwrap().address(), "localhost:4000", "it has the keyboard");
    until_seen(&mut window, "localhost:3000").await;
    rest(&mut window).await;
    for words in [LOCAL_SERVERS, "node", "localhost:5173", "ruby"] {
        assert!(window.visible(words).is_some(), "{words}");
    }
    assert!(window.visible(id(PAGE)).is_none() && window.app.shown_page().is_none());

    window.press("localhost:5173").await;
    let url = "http://localhost:5173/";
    let browser = window.app.browser(tab).unwrap();
    assert_eq!((browser.address(), browser.is_loading()), (url, true));
    let load = Order::Load { tab, request: browser.request(), url: url.into() };
    assert!(window.app.take_page_orders().contains(&load));
    assert!(window.visible(LOCAL_SERVERS).is_none());
}

#[tokio::test(flavor = "multi_thread")]
async fn s7_a_page_is_seen_once_it_comes_with_its_title_in_its_place() {
    let data = tempdir().unwrap();
    let (mut window, ..) = two_threads(data.path()).await;
    let tab = open(&mut window).await;
    window.write("3000").await;
    window.key(named(key::Named::Enter)).await;
    let url = "http://localhost:3000/";
    assert!(window.visible("localhost:3000").is_some(), "the tab says where it goes");
    assert!(window.visible(id("browser-stop")).is_some() && window.visible(id("browser-reload")).is_none());
    let loading = State { url: Some(url.into()), loading: true, progress: 0.4, ..State::default() };
    told(&mut window, tab, Report::State(loading)).await;
    assert!(window.moves(), "the line grows");
    rest(&mut window).await;
    assert!(window.app.browser(tab).unwrap().is_loading(), "it rests also while it waits");
    assert!(window.app.shown_page().is_none(), "nothing is drawn yet");

    comes(&mut window, tab, url, "My app").await;
    let (shown, bounds) = window.app.shown_page().expect("it is seen");
    assert_eq!((shown, Some(bounds)), (tab, window.visible(id(PAGE))));
    let panel = window.visible(id("side-panel")).unwrap();
    let field = window.visible(id(ADDRESS)).unwrap();
    assert_eq!(bounds.x + bounds.width, panel.x + panel.width);
    assert_eq!(bounds.y + bounds.height, panel.y + panel.height);
    assert!(bounds.y > field.y + field.height && bounds.x > panel.x);
    let mut places = window.app.take_page_orders().into_iter().filter_map(|order| match order {
        Order::Show(place) => place,
        _ => None,
    });
    let place = places.next_back().unwrap();
    assert!(place.seen && !place.stretches && place.bounds == bounds);
    assert!(window.visible("My app").is_some());
    assert!(window.visible(id("browser-reload")).is_some());
    assert!(!window.moves(), "nothing moves at rest");

    // Without a title, where it is.
    told(&mut window, tab, Report::State(page(url, " "))).await;
    assert!(window.visible("My app").is_none() && window.visible("localhost:3000").is_some());
}

#[tokio::test(flavor = "multi_thread")]
async fn s7_back_forward_reload_and_stop_only_when_they_can() {
    let data = tempdir().unwrap();
    let (mut window, ..) = two_threads(data.path()).await;
    let tab = open(&mut window).await;
    window.app.take_page_orders();
    for button in ["browser-back", "browser-forward", "browser-reload", "browser-external"] {
        window.press(id(button)).await;
    }
    let orders = window.app.take_page_orders();
    assert!(orders.iter().all(|order| matches!(order, Order::Show(_))), "{orders:?}");

    let url = "http://localhost:3000/";
    go(&mut window, tab, "3000").await;
    comes(&mut window, tab, url, "App").await;
    let state = State { back: true, forward: true, ..page(url, "App") };
    told(&mut window, tab, Report::State(state)).await;
    window.app.take_page_orders();
    window.press(id("browser-back")).await;
    window.press(id("browser-forward")).await;
    window.press(id("browser-reload")).await;
    let last = window.app.browser(tab).unwrap().request();
    assert_eq!(
        window.app.take_page_orders(),
        [
            Order::Back { tab, request: last - 2 },
            Order::Forward { tab, request: last - 1 },
            Order::Reload { tab, request: last },
        ]
    );

    // Stopped, what was asked for stays written, and what it says of it is late.
    go(&mut window, tab, "example.com").await;
    let asked = window.app.browser(tab).unwrap().request();
    window.press(id("browser-stop")).await;
    let browser = window.app.browser(tab).unwrap();
    assert_eq!((browser.address(), browser.url()), ("https://example.com/", Some(url)));
    let stop = Order::Stop { tab, request: browser.request() };
    assert!(!browser.is_loading() && window.app.take_page_orders().contains(&stop));
    act(&mut window, Event::Told { tab, request: asked, report: Report::Committed }).await;
    assert_eq!(window.app.browser(tab).unwrap().address(), "https://example.com/");
}

#[tokio::test(flavor = "multi_thread")]
async fn s7_an_error_has_its_reason_and_retry_in_the_place_of_the_page() {
    let data = tempdir().unwrap();
    let (mut window, ..) = two_threads(data.path()).await;
    let tab = open(&mut window).await;
    let (first, second) = ("http://localhost:3000/", "http://localhost:4000/");
    let refused = "localhost:4000 refused to connect";
    go(&mut window, tab, "3000").await;
    let old = window.app.browser(tab).unwrap().request();
    go(&mut window, tab, "4000").await;
    let late = Report::Failed { url: Some(first.into()), reason: "late".into(), gone: false };
    act(&mut window, Event::Told { tab, request: old, report: late }).await;
    let browser = window.app.browser(tab).unwrap();
    assert!(browser.failure().is_none() && browser.url() == Some(second), "of the one before");

    fails(&mut window, tab, second, refused).await;
    assert!(window.moves(), "it comes with motion");
    rest(&mut window).await;
    assert!(window.visible(refused).is_some() && window.app.shown_page().is_none());
    window.press(RETRY).await;
    let browser = window.app.browser(tab).unwrap();
    let load = Order::Load { tab, request: browser.request(), url: second.into() };
    assert!(window.app.take_page_orders().contains(&load));
    assert!(window.visible(refused).is_some(), "it stays until there is something else");
    comes(&mut window, tab, second, "Now it works").await;
    assert!(window.visible(refused).is_none() && window.app.shown_page().is_some());

    // Over a page, back goes to it.
    go(&mut window, tab, "file:///etc/hosts").await;
    assert!(window.app.shown_page().is_none() && window.visible(RETRY).is_none());
    assert_eq!(window.app.browser(tab).unwrap().address(), "file:///etc/hosts");
    assert!(!window.app.take_page_orders().iter().any(|order| matches!(order, Order::Load { .. })));
    window.press(id("browser-back")).await;
    rest(&mut window).await;
    assert!(window.app.shown_page().is_some());
    assert_eq!(window.app.browser(tab).unwrap().address(), second);

    // Asked for and not there: the page stays, with its own address, and an error if there is a reason.
    go(&mut window, tab, "example.com").await;
    told(&mut window, tab, Report::Ended(None)).await;
    let browser = window.app.browser(tab).unwrap();
    assert!((browser.address(), browser.is_loading()) == (second, false) && browser.failure().is_none());
    go(&mut window, tab, "example.com/a.zip").await;
    told(&mut window, tab, Report::Ended(Some("It is a download".into()))).await;
    rest(&mut window).await;
    assert!(window.visible("It is a download").is_some());
    assert_eq!(window.app.browser(tab).unwrap().address(), "https://example.com/a.zip");
    window.press(id("browser-back")).await;
    assert_eq!(window.app.browser(tab).unwrap().address(), second);
    // A link of the page itself changes nothing.
    told(&mut window, tab, Report::Ended(Some("It is a download".into()))).await;
    assert!(window.app.browser(tab).unwrap().failure().is_none());
    // A page may make its address and its title as long as it wants.
    let long = format!("{second}{}", "a".repeat(5_000_000));
    told(&mut window, tab, Report::State(page(&long, &"ñ".repeat(1_000_000)))).await;
    assert!(window.app.browser(tab).unwrap().address().len() <= 8_192);

    // Its process ended: there is nothing behind.
    let stopped = Report::Failed { url: Some(second.into()), reason: "It stopped".into(), gone: true };
    told(&mut window, tab, stopped).await;
    assert!(!window.app.browser(tab).unwrap().goes_back());
}

#[tokio::test(flavor = "multi_thread")]
async fn s7_a_page_is_hidden_under_the_app_and_while_the_panel_slides() {
    let data = tempdir().unwrap();
    let (mut window, one, two) = two_threads(data.path()).await;
    let tab = open(&mut window).await;
    go(&mut window, tab, "3000").await;
    comes(&mut window, tab, "http://localhost:3000/", "App").await;
    let (_, before) = window.app.shown_page().unwrap();

    window.send(Message::Choices(choices::Event::Toggle(choices::Control::Permission))).await;
    assert!(window.app.open_menu().is_some() && window.app.shown_page().is_none(), "a menu");
    window.send(Message::Choices(choices::Event::Toggle(choices::Control::Permission))).await;
    assert!(window.app.shown_page().is_some());
    window.send(Message::Delete(delete_dialog::Event::Ask)).await;
    assert!(window.app.shown_page().is_none(), "a question");
    window.send(Message::Escape).await;
    assert!(window.app.shown_page().is_some());
    window.send(Message::OpenSettings).await;
    assert!(window.app.shown_page().is_none());
    window.send(Message::CloseSettings).await;
    rest(&mut window).await;
    assert_eq!(window.app.shown_page(), Some((tab, before)));

    window.app.take_page_orders();
    window.press(id("side-panel-maximize")).await;
    rest(&mut window).await;
    let places: Vec<_> = window.app.take_page_orders();
    let seen = |order: &Order| matches!(order, Order::Show(Some(place)) if place.seen);
    assert!(places.iter().any(|order| !seen(order)), "not while it slides");
    assert!(seen(places.last().unwrap()));
    let (_, wide) = window.app.shown_page().unwrap();
    assert_eq!(Some(wide), window.visible(id(PAGE)));
    assert!(wide.width > before.width);
    window.press(id("side-panel-maximize")).await;
    rest(&mut window).await;

    // The edge is dragged: it goes along.
    window.send(Message::SidePanel(Panel::Grabbed)).await;
    window.app.take_page_orders();
    for x in [800.0, 790.0, 780.0] {
        window.send(Message::SidePanel(Panel::Dragged(x))).await;
        assert_eq!(window.app.shown_page().map(|(_, bounds)| bounds), window.visible(id(PAGE)));
    }
    assert!(window.app.take_page_orders().iter().all(seen));
    window.send(Message::SidePanel(Panel::Released)).await;
    // So it does with the window.
    window.resize(Size::new(1300.0, 820.0)).await;
    assert_eq!(window.app.shown_page().map(|(_, bounds)| bounds), window.visible(id(PAGE)));
    rest(&mut window).await;

    window.send(Message::Open(two)).await;
    assert!(window.app.shown_page().is_none(), "another thread");
    assert!(window.app.take_page_orders().contains(&Order::Show(None)));
    window.send(Message::Open(one)).await;
    rest(&mut window).await;
    assert_eq!(window.app.shown_page().map(|(tab, _)| tab), Some(tab), "it went on meanwhile");
    window.send(Message::SidePanel(Panel::Launcher)).await;
    assert!(window.app.shown_page().is_none());
    window.send(Message::SidePanel(Panel::Choose(tab))).await;
    rest(&mut window).await;
    window.send(Message::SidePanel(Panel::Toggle)).await;
    assert!(window.app.shown_page().is_none(), "the panel is closed");
}

#[tokio::test(flavor = "multi_thread")]
async fn s7_each_tab_has_its_page_which_ends_with_it() {
    let data = tempdir().unwrap();
    let (mut window, ..) = two_threads(data.path()).await;
    let first = open(&mut window).await;
    go(&mut window, first, "3000").await;
    comes(&mut window, first, "http://localhost:3000/", "First").await;
    let second = open(&mut window).await;
    assert!(second != first && window.app.shown_page().is_none());
    go(&mut window, second, "4000").await;
    comes(&mut window, second, "http://localhost:4000/", "Second").await;
    assert_eq!(window.app.shown_page().map(|(tab, _)| tab), Some(second));
    assert!(window.visible("First").is_some(), "both have their names");

    window.app.take_page_orders();
    window.send(Message::SidePanel(Panel::Close(second))).await;
    rest(&mut window).await;
    let orders = window.app.take_page_orders();
    assert!(orders.contains(&Order::Close(second)) && !orders.contains(&Order::Close(first)));
    assert_eq!(window.app.shown_page().map(|(tab, _)| tab), Some(first));
    let report = Report::State(page("http://localhost:4000/", "Late"));
    act(&mut window, Event::Told { tab: second, request: u64::MAX, report }).await;
    assert!(window.app.browser(second).is_none() && window.count("Late") == 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn s7_the_keyboard_goes_to_the_page_and_back() {
    let data = tempdir().unwrap();
    let (mut window, ..) = two_threads(data.path()).await;
    let tab = open(&mut window).await;
    window.write("half").await;
    act(&mut window, Event::Typed(tab, "3000".into())).await;
    act(&mut window, Event::Go(tab)).await;
    comes(&mut window, tab, "http://localhost:3000/", "App").await;
    act(&mut window, Event::Typed(tab, "not sent".into())).await;
    told(&mut window, tab, Report::Keyboard(true)).await;
    window.write("x").await;
    let address = |window: &Window| window.app.browser(tab).unwrap().address().to_owned();
    assert_eq!(address(&window), "http://localhost:3000/", "no field has it");

    // Cmd+L pressed in the page.
    window.app.take_page_orders();
    told(&mut window, tab, Report::Shortcut(Shortcut::Address)).await;
    assert_eq!(window.app.take_page_orders(), [Order::TakeKeyboard]);
    window.write("5173").await;
    assert_eq!(address(&window), "5173", "all of it was selected");

    // The terminal under the chat takes it without a click.
    told(&mut window, tab, Report::Keyboard(true)).await;
    window.app.take_page_orders();
    window.send(Message::ToggleTerminal).await;
    assert!(window.app.take_page_orders().contains(&Order::TakeKeyboard));

    // Pressed out of the page.
    let press = |letter, modifiers| {
        let event = iced::Event::Keyboard(pressed(letter, modifiers));
        match browser_key(event, iced::event::Status::Ignored, iced::window::Id::unique()) {
            Some(Message::Browser(Event::Shortcut(shortcut))) => Some(shortcut),
            _ => None,
        }
    };
    let shortcuts = ["l", "r", "[", "]"].map(|letter| press(letter, Modifiers::COMMAND));
    let all = [Shortcut::Address, Shortcut::Reload, Shortcut::Back, Shortcut::Forward];
    assert_eq!(shortcuts, all.map(Some));
    assert_eq!(press("l", Modifiers::empty()), None);
    assert_eq!(press("r", Modifiers::COMMAND | Modifiers::SHIFT), None);
    act(&mut window, Event::Shortcut(Shortcut::Reload)).await;
    let request = window.app.browser(tab).unwrap().request();
    assert!(window.app.take_page_orders().contains(&Order::Reload { tab, request }));
}

#[tokio::test(flavor = "multi_thread")]
async fn s7_the_chevron_of_the_launcher_opens_a_local_server_in_a_new_tab() {
    let data = tempdir().unwrap();
    let (mut window, ..) = two_threads(data.path()).await;
    window.send(Message::SidePanel(Panel::Toggle)).await;
    rest(&mut window).await;
    window.press(id(CHOICES)).await;
    assert!(window.app.launcher_shown(), "it does not open the view of its row");
    until_seen(&mut window, "localhost:3000").await;
    rest(&mut window).await;
    assert!(window.visible("ruby").is_some());
    window.key(named(key::Named::Escape)).await;
    assert!(window.visible("ruby").is_none());

    // What was read before is there at once.
    window.press(id(CHOICES)).await;
    window.key(named(key::Named::ArrowDown)).await;
    window.key(named(key::Named::Enter)).await;
    let tab = window.app.shown_browser().expect("a tab");
    assert_eq!(window.app.browser(tab).unwrap().url(), Some("http://localhost:5173/"));
    window.write("x").await;
    assert_eq!(window.app.browser(tab).unwrap().address(), "http://localhost:5173/");
    rest(&mut window).await;
    window.send(Message::SidePanel(Panel::Launcher)).await;
    assert!(window.visible("ruby").is_none(), "its menu is closed");
}

#[tokio::test(flavor = "multi_thread")]
async fn s7_without_local_servers_or_if_they_cannot_be_read_it_says_so() {
    let data = tempdir().unwrap();
    let (mut window, ..) = two_threads(data.path()).await;
    window.send(Message::SidePanel(Panel::Toggle)).await;
    rest(&mut window).await;
    window.press(id(CHOICES)).await;
    until_seen(&mut window, "localhost:3000").await;
    let servers = |servers| Event::Servers { request: 1, servers };
    act(&mut window, servers(Ok(Vec::new()))).await;
    assert!(window.visible(NO_SERVERS).is_some());
    act(&mut window, servers(Err("lsof is not there".into()))).await;
    assert!(window.visible("lsof is not there").is_some());
    rest(&mut window).await;
    window.press(RETRY).await;
    until_seen(&mut window, "localhost:3000").await;
    let late = vec![LocalServer { port: 9999, program: "late".into() }];
    act(&mut window, servers(Ok(late))).await;
    assert!(window.visible("localhost:9999").is_none(), "of the time before");
}

#[tokio::test(flavor = "multi_thread")]
async fn s7_the_page_opens_in_the_default_browser() {
    let data = tempdir().unwrap();
    let (mut window, ..) = two_threads(data.path()).await;
    let (opener, opened) = (data.path().join("opener"), data.path().join("opened"));
    program(&opener, &format!("echo \"$@\" > '{}'", opened.display()));
    window.app = window.app.with_link_opener(&opener);
    let tab = open(&mut window).await;
    go(&mut window, tab, "localhost:3000/a").await;
    comes(&mut window, tab, "http://localhost:3000/a", "App").await;
    window.press(id("browser-external")).await;
    for _ in 0..100 {
        window.wait(Duration::from_millis(20)).await;
        if fs::read_to_string(&opened).is_ok_and(|url| !url.is_empty()) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(fs::read_to_string(&opened).unwrap().trim(), "http://localhost:3000/a");
}

#[cfg(target_os = "macos")]
#[test]
fn s7_the_bundle_lets_pages_without_https_load() {
    let plist = Path::new(env!("CARGO_MANIFEST_DIR")).join("macos/Info.plist");
    for key in ["NSAllowsLocalNetworking", "NSAllowsArbitraryLoadsInWebContent"] {
        let value = std::process::Command::new("/usr/bin/plutil")
            .args(["-extract", &format!("NSAppTransportSecurity.{key}"), "raw", "-o", "-"])
            .arg(&plist)
            .output()
            .unwrap();
        assert_eq!(String::from_utf8_lossy(&value.stdout).trim(), "true", "{key}");
    }
}
