//! S9: the issues and pull requests linked to a thread, in the side panel.

mod common;
#[path = "common/github.rs"]
mod github;

use std::fs;
use std::time::Duration;

use common::boot;
use common::window::Window;
use github::{Place, open, opens, place, rest, until};
use iced::Size;
use iced::keyboard::{self, Key, Location, Modifiers, key};
use iced_test::selector::id;
use talo_app::Message;
use talo_app::side_panel::links::{EMPTY, Event};
use talo_app::side_panel::pull_request::RETRY;
use talo_app::side_panel::{self, Kind};
use talo_core::Core;
use talo_core::errors::AppError;
use talo_core::github::{GitHubLink, ItemState, LinkedItem};

const ISSUE: &str = r#"{"title":"It breaks","state":"open"}"#;
const PULL: &str = r#"{"title":"Fix it","state":"closed","pull_request":{"merged_at":"2026-01-01T00:00:00Z"}}"#;

fn enter() -> keyboard::Event {
    keyboard::Event::KeyPressed {
        key: Key::Named(key::Named::Enter),
        modified_key: Key::Named(key::Named::Enter),
        physical_key: key::Physical::Code(key::Code::Enter),
        location: Location::Standard,
        modifiers: Modifiers::empty(),
        text: None,
        repeat: false,
    }
}

async fn write(window: &mut Window, text: &str) {
    window.press(id("link-field")).await;
    window.write(text).await;
    window.key(enter()).await;
}

async fn kept(place: &Place) -> Vec<String> {
    let core = Core::initialize(place.data.clone()).unwrap();
    core.links(place.thread.clone()).await.unwrap().iter().map(GitHubLink::url).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn s9_links_are_added_opened_and_unlinked() {
    let (mut window, place) = place("acme/linked").await;
    fs::write(place.github.join("3.json"), ISSUE).unwrap();
    fs::write(place.github.join("4.json"), PULL).unwrap();
    open(&mut window, Kind::Links).await;
    until(&mut window, EMPTY).await;
    rest(&mut window).await;

    write(&mut window, "#3").await;
    until(&mut window, "It breaks").await;
    rest(&mut window).await;
    assert!(window.visible("acme/linked#3 · Open").is_some());
    write(&mut window, "https://github.com/acme/linked/pull/4/files").await;
    until(&mut window, "Fix it").await;
    rest(&mut window).await;
    assert!(window.visible("acme/linked#4 · Merged").is_some());
    let [issue, pull] = [
        "https://github.com/acme/linked/issues/3",
        "https://github.com/acme/linked/pull/4",
    ];
    assert_eq!(kept(&place).await, [issue, pull]);

    write(&mut window, "acme/linked#4").await;
    until(&mut window, "acme/linked#4 is already linked.").await;
    window.write("x").await;
    rest(&mut window).await;
    assert!(window.visible("acme/linked#4 is already linked.").is_none());
    window.key(enter()).await;
    until(&mut window, "That is not a link to a GitHub issue or pull request.").await;
    assert_eq!(kept(&place).await.len(), 2);

    window.press("Fix it").await;
    opens(&mut window, &place, &[pull]).await;

    window.press(id("unlink")).await;
    assert!(window.moves(), "its line folds");
    window.wait(Duration::from_millis(400)).await;
    rest(&mut window).await;
    assert_eq!(window.count("It breaks"), 0);
    assert_eq!(kept(&place).await, [pull]);

    // Another thread has its own, and they are there after a restart.
    window.send(Message::Open(place.other.clone())).await;
    open(&mut window, Kind::Links).await;
    until(&mut window, EMPTY).await;
    let mut window = Window::open(boot(place.data.clone()).await, Size::new(1280.0, 800.0)).await;
    window.send(Message::Open(place.thread.clone())).await;
    open(&mut window, Kind::Links).await;
    until(&mut window, "Fix it").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn s9_one_that_cannot_be_read_shows_its_link_and_why() {
    let (mut window, place) = place("acme/lost").await;
    open(&mut window, Kind::Links).await;
    until(&mut window, EMPTY).await;
    write(&mut window, "#9").await;
    let why = "acme/lost#9 · It does not exist, or your account cannot see it";
    until(&mut window, why).await;
    rest(&mut window).await;
    assert!(window.visible("#9").is_some());
    fs::write(place.github.join("9.json"), ISSUE).unwrap();
    window.press(RETRY).await;
    until(&mut window, "It breaks").await;
    rest(&mut window).await;
    assert!(window.visible(RETRY).is_none());

    // What was known stays when it cannot be read any more.
    fs::remove_file(place.github.join("9.json")).unwrap();
    window.press(id("links-refresh")).await;
    until(&mut window, why).await;
    assert!(window.visible("It breaks").is_some());
}

#[tokio::test(flavor = "multi_thread")]
async fn s9_a_late_answer_is_ignored() {
    let (mut window, place) = place("acme/later").await;
    fs::write(place.github.join("3.json"), ISSUE).unwrap();
    let tab = open(&mut window, Kind::Links).await;
    until(&mut window, EMPTY).await;
    write(&mut window, "#3").await;
    until(&mut window, "It breaks").await;
    let link = GitHubLink::parse("acme/later#3", None).unwrap();
    let item = LinkedItem { title: "Older".into(), state: ItemState::Open, pull: false };
    let late = Event::Item { tab, request: 0, link: link.clone(), result: Ok(item) };
    window.send(Message::Links(late)).await;
    assert!(window.visible("It breaks").is_some());

    // Linked again while its line still folds: it stays.
    window.send(Message::Links(Event::Unlink { tab, link: link.clone() })).await;
    window.send(Message::Links(Event::Unlinked {
        tab,
        link: link.clone(),
        result: Err(AppError::new("storage", "The disk is full")),
    })).await;
    assert!(window.visible("Could not unlink acme/later#3: The disk is full").is_some());
    rest(&mut window).await;
    assert!(window.visible("It breaks").is_some());

    window.send(Message::SidePanel(side_panel::Event::Close(tab))).await;
    window.send(Message::Links(Event::Added { tab, result: Ok(link) })).await;
    assert!(window.app.side_tabs().is_empty());
}
