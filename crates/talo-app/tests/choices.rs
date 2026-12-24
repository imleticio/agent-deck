//! HU #33: choosing the model and the effort of a thread under its message field, with the keys and
//! the clicks of a window, against the fake `claude` of `common/claude.rs`.

mod common;

use common::claude::{chats, fake, open, pull_until, send, start, type_text};
use common::window::Window;
use common::{boot, claude};
use iced::keyboard::{self, Key, Location, Modifiers, key};
use iced::{Point, Size, mouse};
use talo_app::choices::{
    Control, DEFAULT_EFFORT, EFFORT_BAR, Event, NO_EFFORT, NO_MODEL, NO_MODELS, Pick, SEARCH_MODELS,
    SHOW_MORE, USE_DEFAULT,
};
use talo_app::icons::Icon;
use talo_app::{App, Message, background};
use talo_core::Core;
use tokio::sync::{Mutex, MutexGuard};

const SIZE: Size = Size::new(1100.0, 700.0);
const ALL: [&str; 4] = ["Claude default", "Sonnet", "Opus", "Haiku 4.5"];

/// The log of the fake is one for the whole binary.
static TURN: Mutex<()> = Mutex::const_new(());

async fn alone() -> MutexGuard<'static, ()> {
    TURN.lock().await
}

fn named(named: key::Named, repeat: bool) -> keyboard::Event {
    keyboard::Event::KeyPressed {
        key: Key::Named(named),
        modified_key: Key::Named(named),
        physical_key: key::Physical::Unidentified(key::NativeCode::Unidentified),
        location: Location::Standard,
        modifiers: Modifiers::empty(),
        text: None,
        repeat,
    }
}

fn press(key: key::Named) -> keyboard::Event {
    named(key, false)
}

fn command(letter: &str, modifiers: Modifiers) -> keyboard::Event {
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

async fn pick(app: &mut App, pick: Pick) {
    send(app, Message::Choices(Event::Pick(pick))).await;
}

async fn model(app: &mut App, id: &str) {
    pick(app, Pick::Model(Some(id.into()))).await;
}

async fn effort(app: &mut App, level: &str) {
    pick(app, Pick::Effort(Some(level.into()))).await;
}

/// Loads the models, as opening the menu does.
async fn load(app: &mut App) {
    for _ in 0..2 {
        send(app, Message::Choices(Event::Toggle(Control::Model))).await;
    }
}

fn labels(app: &App) -> (String, Option<&str>) {
    (app.model_label().unwrap(), app.effort_label())
}

/// The arguments of the last turn.
fn last_turn() -> String {
    let log = std::fs::read_to_string(fake().join("log")).unwrap();
    let mut turns = log.lines().filter(|line| line.starts_with("args "));
    turns.next_back().unwrap().to_owned()
}

async fn say(app: &mut App, text: &str) {
    let run = start(app, text);
    claude::finish(app, run).await;
}

#[tokio::test]
async fn ca1_the_control_opens_a_menu_with_the_models_and_marks_the_one_in_use() {
    let _alone = alone().await;
    let (_dir, app, ids) = chats(&["A"]).await;
    let mut window = Window::open(app, SIZE).await;
    window.send(Message::Open(ids[0].clone())).await;
    assert_eq!(window.app.open_menu(), None);

    window.press("Claude default".to_owned()).await;
    window.wait(std::time::Duration::from_secs(2)).await;
    assert_eq!(window.app.open_menu(), Some(Control::Model));
    assert_eq!(window.app.menu_options(), ALL);
    for label in ["Sonnet", "Opus", "Haiku 4.5"] {
        assert!(window.visible(label.to_owned()).is_some(), "{label}");
    }
    assert_eq!(SEARCH_MODELS, "Search models");
    assert_eq!(window.app.model_mark(), Some(Icon::Claude));
    assert_eq!(window.app.marked_option().as_deref(), Some("Claude default"));

    window.press("Opus".to_owned()).await;
    assert_eq!(window.app.open_menu(), None);
    window.press("Opus".to_owned()).await;
    assert_eq!(window.app.marked_option().as_deref(), Some("Opus"));
}

#[tokio::test]
async fn ca2_the_keys_choose_and_the_field_has_the_keyboard_again_with_its_text() {
    let _alone = alone().await;
    let (_dir, mut app, ids) = chats(&["A"]).await;
    open(&mut app, &ids[0]).await;
    load(&mut app).await;
    type_text(&mut app, "hi");
    let mut window = Window::open(app, SIZE).await;
    window.key(command("m", Modifiers::COMMAND | Modifiers::SHIFT)).await;
    assert_eq!(window.app.open_menu(), Some(Control::Model));

    for (key, marked) in [
        (key::Named::ArrowUp, "Claude default"),
        (key::Named::ArrowDown, "Sonnet"),
        (key::Named::ArrowDown, "Opus"),
        (key::Named::ArrowDown, "Haiku 4.5"),
        (key::Named::ArrowDown, "Haiku 4.5"),
        (key::Named::ArrowUp, "Opus"),
    ] {
        window.key(press(key)).await;
        assert_eq!(window.app.marked_option().as_deref(), Some(marked));
    }
    window.key(press(key::Named::Enter)).await;
    assert_eq!(window.app.open_menu(), None);
    assert_eq!(labels(&window.app), ("Opus".into(), Some(DEFAULT_EFFORT)));
    // Held, that Enter does not send the text.
    window.key(named(key::Named::Enter, true)).await;
    assert!(!window.app.is_running());

    window.write("!").await;
    let text = window.app.composer_text();
    assert!(text.contains("hi") && text.contains('!') && text.len() == 3, "{text}");
}

#[tokio::test]
async fn ca2_esc_and_a_click_outside_close_without_choosing() {
    let _alone = alone().await;
    let (_dir, mut app, ids) = chats(&["A"]).await;
    open(&mut app, &ids[0]).await;
    load(&mut app).await;
    let mut window = Window::open(app, SIZE).await;
    let toggle = || Message::Choices(Event::Toggle(Control::Model));

    window.send(toggle()).await;
    window.key(press(key::Named::ArrowDown)).await;
    window.key(press(key::Named::Escape)).await;
    assert_eq!(window.app.open_menu(), None);

    window.send(toggle()).await;
    // Where `New thread` is: the click only closes the menu.
    let row = window.visible("New thread".to_owned()).unwrap();
    window.click(row.center()).await;
    assert_eq!(window.app.open_menu(), None);
    assert!(window.app.chat().is_some());
    assert_eq!(window.app.model(), None);

    // Neither do the keys of the menu write behind it.
    window.send(toggle()).await;
    window.write("son").await;
    assert_eq!(window.app.composer_text().trim(), "");
    assert_eq!(window.app.menu_options(), ["Sonnet"]);
    // The app's shortcuts still work, and what they open has no menu.
    window.key(command("n", Modifiers::COMMAND)).await;
    assert!(window.app.draft().is_some());
    assert_eq!(window.app.open_menu(), None);
}

#[tokio::test]
async fn ca2_esc_with_a_reply_running_only_closes_the_menu_also_held() {
    let _alone = alone().await;
    let (_dir, mut app, ids) = chats(&["A"]).await;
    open(&mut app, &ids[0]).await;
    load(&mut app).await;
    let mut run = start(&mut app, "lento");
    for message in pull_until(&mut run, |message| message.contains("Pensando")).await {
        send(&mut app, message).await;
    }
    let mut window = Window::open(app, SIZE).await;
    for control in [Control::Model, Control::Permission] {
        window.send(Message::Choices(Event::Toggle(control))).await;
        window.key(press(key::Named::Escape)).await;
        assert_eq!(window.app.open_menu(), None);
        for _ in 0..3 {
            window.key(named(key::Named::Escape, true)).await;
        }
        assert!(window.app.is_running());
        let answers = std::fs::read_to_string(fake().join("answers")).unwrap_or_default();
        assert!(!answers.contains("interrupt"), "{answers}");
    }
    // Pressed again, it stops it as always.
    window.key(press(key::Named::Escape)).await;
    window.finish(run).await;
    assert!(!window.app.is_running());
}

#[tokio::test]
async fn ca3_the_search_looks_in_names_and_ids_in_any_case() {
    let _alone = alone().await;
    let (_dir, mut app, ids) = chats(&["A"]).await;
    open(&mut app, &ids[0]).await;
    send(&mut app, Message::Choices(Event::Toggle(Control::Model))).await;
    let mut window = Window::open(app, SIZE).await;
    for (query, found) in [
        ("SON", &["Sonnet"][..]),
        ("claude-haiku", &["Haiku 4.5"]),
        ("zzz", &[]),
        ("", &ALL),
    ] {
        window.send(Message::Choices(Event::Search(query.into()))).await;
        assert_eq!(window.app.menu_options(), found, "{query}");
        assert_eq!(window.count(NO_MODELS), usize::from(found.is_empty()));
    }
    // Enter with nothing found chooses nothing.
    window.send(Message::Choices(Event::Search("zzz".into()))).await;
    window.key(press(key::Named::Enter)).await;
    assert_eq!(window.app.model(), None);
}

#[tokio::test]
async fn ca4_the_effort_is_there_only_for_a_model_that_has_it() {
    let _alone = alone().await;
    let (_dir, mut app, ids) = chats(&["A"]).await;
    open(&mut app, &ids[0]).await;
    load(&mut app).await;
    assert_eq!(app.effort_label(), None);

    model(&mut app, "sonnet").await;
    assert_eq!(labels(&app), ("Sonnet".into(), Some("Default effort")));
    assert_eq!(app.effort_levels(), ["low", "medium", "high"]);
    effort(&mut app, "low").await;
    // Opus has it too, but not `high`.
    model(&mut app, "opus").await;
    assert_eq!(labels(&app), ("Opus".into(), Some("Low")));
    assert_eq!(app.effort_levels(), ["low", "xhigh", "turbo"]);
    model(&mut app, "sonnet").await;
    effort(&mut app, "high").await;
    model(&mut app, "opus").await;
    assert_eq!(labels(&app), ("Opus".into(), Some("Default effort")));

    model(&mut app, "claude-haiku-4-5").await;
    assert_eq!(labels(&app), ("Haiku 4.5".into(), None));
    pick(&mut app, Pick::Model(None)).await;
    assert_eq!(labels(&app), ("Claude default".into(), None));
}

#[tokio::test]
async fn ca5_the_choice_reaches_claude_and_one_during_a_reply_waits_for_the_next() {
    let _alone = alone().await;
    let (_dir, mut app, ids) = chats(&["A"]).await;
    open(&mut app, &ids[0]).await;
    load(&mut app).await;
    model(&mut app, "sonnet").await;
    effort(&mut app, "high").await;
    let mut run = start(&mut app, "hola");
    let started = pull_until(&mut run, |message| message.contains("Started")).await;
    model(&mut app, "claude-haiku-4-5").await;
    for message in started {
        send(&mut app, message).await;
    }
    claude::finish(&mut app, run).await;
    assert!(last_turn().ends_with("--model sonnet --effort high"), "{}", last_turn());

    say(&mut app, "hola").await;
    assert!(last_turn().ends_with("--model claude-haiku-4-5"), "{}", last_turn());
    pick(&mut app, Pick::Model(None)).await;
    say(&mut app, "hola").await;
    assert!(!last_turn().contains("--model"), "{}", last_turn());
    assert!(!last_turn().contains("--effort"), "{}", last_turn());
}

#[tokio::test]
async fn ca6_a_thread_keeps_its_choice_and_a_new_one_starts_with_the_last() {
    let _alone = alone().await;
    let (dir, mut app, ids) = chats(&["A"]).await;
    open(&mut app, &ids[0]).await;
    load(&mut app).await;
    model(&mut app, "sonnet").await;
    effort(&mut app, "high").await;

    send(&mut app, Message::NewConversation).await;
    assert_eq!(labels(&app), ("Sonnet".into(), Some("High")));
    say(&mut app, "hola").await;
    assert!(last_turn().ends_with("--model sonnet --effort high"), "{}", last_turn());
    let b = app.selected().unwrap().to_owned();
    pick(&mut app, Pick::Model(None)).await;
    open(&mut app, &ids[0]).await;
    assert_eq!(labels(&app), ("Sonnet".into(), Some("High")));
    // The last choice was the default.
    send(&mut app, Message::NewConversation).await;
    assert_eq!(labels(&app), ("Claude default".into(), None));
    // One picked in the draft is its own, and the last one.
    model(&mut app, "opus").await;
    assert_eq!(background::load(dir.path()).last_models["claude"].model_id, "opus");
    drop(app);

    let mut app = boot(dir.path().into()).await;
    assert_eq!(app.model().unwrap().model_id, "opus");
    open(&mut app, &ids[0]).await;
    // Before the list is loaded, as it is stored.
    assert_eq!(labels(&app), ("sonnet".into(), Some("High")));
    open(&mut app, &b).await;
    assert_eq!(app.model(), None);
}

#[tokio::test]
async fn ca6_quick_choices_are_stored_in_order_and_a_list_read_before_does_not_undo_them() {
    let _alone = alone().await;
    let (dir, mut app, ids) = chats(&["A"]).await;
    let old = app.sidebar().clone();
    open(&mut app, &ids[0]).await;
    load(&mut app).await;
    let choose = |id: &str| Message::Choices(Event::Pick(Pick::Model(Some(id.into()))));
    let first = app.update(choose("sonnet"));
    let second = app.update(choose("opus"));
    assert!(app.is_busy(), "closing waits for it");
    common::run(&mut app, second).await;
    common::run(&mut app, first).await;
    let core = Core::initialize(dir.path().into()).unwrap();
    let stored = core.get_conversation(ids[0].clone()).await.unwrap();
    assert_eq!(stored.model.unwrap().model_id, "opus");

    send(&mut app, Message::SidebarLoaded(Ok(old))).await;
    open(&mut app, &ids[0]).await;
    assert_eq!(app.model().unwrap().model_id, "opus");
}

#[tokio::test]
async fn ca8_a_model_that_is_gone_gives_the_message_back_and_another_can_be_chosen() {
    let _alone = alone().await;
    let (dir, app, ids) = chats(&["A"]).await;
    drop(app);
    let core = Core::initialize(dir.path().into()).unwrap();
    let gone = talo_core::agents::AgentModelChoice {
        provider_id: "claude".into(),
        model_id: "retired".into(),
        variant: None,
    };
    core.choose_model(ids[0].clone(), Some(gone)).await.unwrap();
    drop(core);
    let mut app = boot(dir.path().into()).await;
    open(&mut app, &ids[0]).await;
    say(&mut app, "hola").await;
    let error = app.chat().unwrap().error.clone().unwrap();
    assert!(error.contains("Selected Claude model is no longer available"), "{error}");
    assert_eq!(app.composer_text().trim(), "hola");
    assert_eq!(app.model_label().as_deref(), Some("retired"));

    load(&mut app).await;
    model(&mut app, "sonnet").await;
    send(&mut app, Message::Send).await;
    assert!(last_turn().ends_with("--model sonnet"), "{}", last_turn());
    assert_eq!(app.chat().unwrap().error, None);
}

/// The models file of the fake, gone at the end.
struct Listed(std::path::PathBuf);

impl Listed {
    fn new(models: &[(&str, &str, bool)]) -> Self {
        let levels = r#""supportedEffortLevels":["low","medium","high","xhigh","max"]"#;
        let models = models.iter().map(|(id, name, older)| {
            format!(r#"{{"value":"{id}","displayName":"{name}","overflow":{older},{levels}}}"#)
        });
        let path = fake().join("models");
        std::fs::write(&path, models.collect::<Vec<_>>().join(",")).unwrap();
        Self(path)
    }
}

impl Drop for Listed {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// The point comes from the cursor.
const MOVED: mouse::Event = mouse::Event::CursorMoved {
    position: Point::ORIGIN,
};

/// What Claude Code 2.1.357 gives, shortened.
const REAL: [(&str, &str, bool); 9] = [
    ("opus", "Opus 5.6", false),
    ("claude-opus-5-5", "Opus 5.5", false),
    ("fable", "Fable 5.2", false),
    ("sonnet", "Sonnet 5.6", false),
    ("claude-sonnet-5-5", "Sonnet 5.5", false),
    ("haiku", "Haiku 5.5", false),
    ("claude-opus-5", "Opus 5", true),
    ("claude-sonnet-5", "Sonnet 5", true),
    ("claude-opus-4-8", "Opus 4.8", true),
];

#[tokio::test]
async fn the_older_models_are_folded_until_asked_for_searched_or_in_use() {
    let _alone = alone().await;
    let _listed = Listed::new(&REAL);
    let (_dir, mut app, ids) = chats(&["A"]).await;
    open(&mut app, &ids[0]).await;
    send(&mut app, Message::Choices(Event::Toggle(Control::Model))).await;
    let mut window = Window::open(app, SIZE).await;
    let options = window.app.menu_options();
    assert_eq!(options.len(), 8);
    assert_eq!(options[6..], ["Haiku 5.5", SHOW_MORE]);

    window.send(Message::Choices(Event::Search("opus".into()))).await;
    assert_eq!(window.app.menu_options(), ["Opus 5.6", "Opus 5.5", "Opus 5", "Opus 4.8"]);
    window.send(Message::Choices(Event::Search(String::new()))).await;

    // The shortcut of `Show more` does nothing: it has none.
    window.key(command("8", Modifiers::COMMAND)).await;
    assert_eq!(window.app.menu_options().len(), 8);
    let panel = window.visible(iced::widget::Id::new("menu")).unwrap();
    window.press(SHOW_MORE.to_owned()).await;
    assert_eq!(window.visible(iced::widget::Id::new("menu")), Some(panel));
    assert!(panel.height < 360.0, "{panel:?}");
    assert_eq!(window.app.open_menu(), Some(Control::Model));
    assert_eq!(window.app.menu_options().len(), 10);
    assert_eq!(window.app.marked_option().as_deref(), Some("Opus 5"));
    window.key(press(key::Named::Enter)).await;
    assert_eq!(window.app.model().unwrap().model_id, "claude-opus-5");

    window.send(Message::Choices(Event::Toggle(Control::Model))).await;
    assert_eq!(window.app.menu_options().len(), 10);
    assert_eq!(window.app.marked_option().as_deref(), Some("Opus 5"));
}

#[tokio::test]
async fn command_and_a_digit_choose_the_model_with_that_shortcut() {
    let _alone = alone().await;
    let (_dir, mut app, ids) = chats(&["A"]).await;
    open(&mut app, &ids[0]).await;
    load(&mut app).await;
    let mut window = Window::open(app, SIZE).await;
    // Only with the menu open.
    window.key(command("3", Modifiers::COMMAND)).await;
    assert_eq!(window.app.model(), None);
    window.send(Message::Choices(Event::Toggle(Control::Model))).await;
    assert!(window.visible("⌘4".to_owned()).is_some());
    window.key(command("9", Modifiers::COMMAND)).await;
    assert_eq!(window.app.open_menu(), Some(Control::Model));
    window.key(command("3", Modifiers::COMMAND)).await;
    assert_eq!(window.app.open_menu(), None);
    assert_eq!(window.app.model().unwrap().model_id, "opus");
    // Not a level of permission.
    let level = window.app.permission();
    window.send(Message::Choices(Event::Toggle(Control::Permission))).await;
    window.key(command("1", Modifiers::COMMAND)).await;
    assert_eq!(window.app.permission(), level);
}

#[tokio::test]
async fn the_bar_and_its_keys_set_the_effort_with_the_menu_open() {
    let _alone = alone().await;
    let _listed = Listed::new(&REAL);
    let (dir, mut app, ids) = chats(&["A"]).await;
    open(&mut app, &ids[0]).await;
    load(&mut app).await;
    let mut window = Window::open(app, SIZE).await;
    let toggle = || Message::Choices(Event::Toggle(Control::Model));
    window.send(toggle()).await;
    assert_eq!(window.count(NO_MODEL), 1);
    assert!(window.visible(iced::widget::Id::new(EFFORT_BAR)).is_none());
    window.key(press(key::Named::ArrowRight)).await;
    assert_eq!(window.app.model(), None);
    window.key(command("2", Modifiers::COMMAND)).await;

    window.send(toggle()).await;
    let bar = window.visible(iced::widget::Id::new(EFFORT_BAR)).unwrap();
    for (part, level) in [(0.02, "Low"), (0.98, "Max"), (0.5, "High"), (0.74, "Extra high")] {
        window.click(Point::new(bar.x + bar.width * part, bar.center_y())).await;
        assert_eq!(window.app.effort_label(), Some(level));
        assert_eq!(window.app.open_menu(), Some(Control::Model));
    }
    window.press(USE_DEFAULT.to_owned()).await;
    assert_eq!(window.app.effort_label(), Some(DEFAULT_EFFORT));
    assert_eq!(window.count(USE_DEFAULT), 0);

    use key::Named::{ArrowLeft, ArrowRight};
    for (key, level) in [
        (ArrowLeft, DEFAULT_EFFORT),
        (ArrowRight, "Low"),
        (ArrowRight, "Medium"),
        (ArrowLeft, "Low"),
        (ArrowLeft, DEFAULT_EFFORT),
        (ArrowRight, "Low"),
    ] {
        window.key(press(key)).await;
        assert_eq!(window.app.effort_label(), Some(level));
    }
    // In a search they move in its text.
    window.write("o").await;
    assert_eq!(window.app.menu_options()[0], "Opus 5.6");
    window.key(press(ArrowRight)).await;
    assert_eq!(window.app.effort_label(), Some("Low"));
    window.key(press(key::Named::Escape)).await;
    assert_eq!(background::load(dir.path()).last_models["claude"].variant.as_deref(), Some("low"));
}

#[tokio::test]
async fn dragging_the_bar_sets_each_level_it_passes() {
    let _alone = alone().await;
    let _listed = Listed::new(&REAL);
    let (_dir, mut app, ids) = chats(&["A"]).await;
    open(&mut app, &ids[0]).await;
    load(&mut app).await;
    model(&mut app, "opus").await;
    let mut window = Window::open(app, SIZE).await;
    window.send(Message::Choices(Event::Toggle(Control::Model))).await;
    let bar = window.visible(iced::widget::Id::new(EFFORT_BAR)).unwrap();
    let at = |part: f32| Point::new(bar.x + bar.width * part, bar.center_y());
    window.mouse(at(0.02), mouse::Event::ButtonPressed(mouse::Button::Left)).await;
    assert_eq!(window.app.effort_label(), Some("Low"));
    window.mouse(at(0.5), MOVED).await;
    assert_eq!(window.app.effort_label(), Some("High"));
    // Out of the bar and past its end it goes on.
    window.mouse(Point::new(bar.x + bar.width + 40.0, bar.y - 60.0), MOVED).await;
    assert_eq!(window.app.effort_label(), Some("Max"));
    window.mouse(at(0.5), mouse::Event::ButtonReleased(mouse::Button::Left)).await;
    window.mouse(at(0.02), MOVED).await;
    assert_eq!(window.app.effort_label(), Some("Max"));
    assert_eq!(window.app.open_menu(), Some(Control::Model));
}

#[tokio::test]
async fn a_model_without_levels_says_so_in_the_place_of_the_bar() {
    let _alone = alone().await;
    let (_dir, mut app, ids) = chats(&["A"]).await;
    open(&mut app, &ids[0]).await;
    load(&mut app).await;
    model(&mut app, "claude-haiku-4-5").await;
    let mut window = Window::open(app, SIZE).await;
    window.send(Message::Choices(Event::Toggle(Control::Model))).await;
    assert_eq!(window.count(NO_EFFORT), 1);
    window.key(press(key::Named::ArrowRight)).await;
    assert_eq!(window.app.model().unwrap().variant, None);
}

#[tokio::test]
async fn the_menu_stays_in_the_window_whatever_its_size() {
    let _alone = alone().await;
    let (_dir, mut app, ids) = chats(&["A"]).await;
    open(&mut app, &ids[0]).await;
    load(&mut app).await;
    let mut window = Window::open(app, SIZE).await;
    for size in [SIZE, Size::new(720.0, 480.0), Size::new(1100.0, 320.0)] {
        for draft in [false, true] {
            window.resize(size).await;
            window
                .send(if draft { Message::NewConversation } else { Message::Open(ids[0].clone()) })
                .await;
            window.send(Message::Choices(Event::Toggle(Control::Model))).await;
            let menu = window.visible(iced::widget::Id::new("menu")).expect("it is seen");
            let end = Point::new(menu.x + menu.width, menu.y + menu.height);
            assert!(menu.x >= 0.0 && menu.y >= 0.0, "{menu:?}");
            assert!(end.x <= size.width && end.y <= size.height, "{menu:?} in {size:?}");
            window.key(press(key::Named::Escape)).await;
        }
    }
}
