//! HU #20 (CA1–CA4, CA7 errors): the Settings screen and the chat background preference, through
//! `App::update` and `talo_app::background`, on temporary data folders, without a window. The
//! native file dialog cannot run headless, so tests send its result (`Message::BackgroundPicked`).

mod common;

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use common::{boot, run};
use iced::Task;
use talo_app::background::{self, MAX_OPACITY, MISSING, NOT_SAVED, Preference, Scope};
use talo_app::{App, Message, Screen};
use talo_core::Core;
use tempfile::tempdir;

/// A real 4×3 PNG.
fn png(dir: &Path, name: &str) -> PathBuf {
    let path = dir.join(name);
    image::RgbImage::from_pixel(4, 3, image::Rgb([200, 80, 40]))
        .save(&path)
        .unwrap();
    path
}

fn preferences(dir: &Path) -> String {
    fs::read_to_string(dir.join("preferences.json")).unwrap()
}

async fn update(app: &mut App, message: Message) {
    let task = app.update(message);
    run(app, task).await;
}

#[tokio::test]
async fn s1_settings_opens_and_closes_and_new_chat_or_a_conversation_go_back() {
    let dir = tempdir().unwrap();
    let core = Core::initialize(dir.path().to_path_buf()).unwrap();
    let chat = core
        .create_conversation(None, "Ideas".into(), None)
        .await
        .unwrap();
    let mut app = boot(dir.path().to_path_buf()).await;
    assert_eq!(app.screen(), Screen::Chat);

    // `Settings` again goes back to what was open (here the startup draft).
    update(&mut app, Message::OpenSettings).await;
    assert_eq!(app.screen(), Screen::Settings);
    update(&mut app, Message::CloseSettings).await;
    assert_eq!(app.screen(), Screen::Chat);
    assert!(app.draft().is_some());

    // A conversation goes back to the chat with it open.
    update(&mut app, Message::OpenSettings).await;
    update(&mut app, Message::Open(chat.id.clone())).await;
    assert_eq!(app.screen(), Screen::Chat);
    assert_eq!(app.selected(), Some(chat.id.as_str()));

    // Closing it keeps the open conversation; `New chat` opens a draft.
    update(&mut app, Message::OpenSettings).await;
    update(&mut app, Message::CloseSettings).await;
    assert_eq!(app.selected(), Some(chat.id.as_str()));
    update(&mut app, Message::OpenSettings).await;
    update(&mut app, Message::NewConversation).await;
    assert_eq!(app.screen(), Screen::Chat);
    assert!(app.draft().is_some());
    assert_eq!(app.selected(), None);

}

#[tokio::test]
async fn s3_s4_defaults_without_a_file_and_nothing_written_until_a_change() {
    let dir = tempdir().unwrap();
    let app = boot(dir.path().to_path_buf()).await;

    assert_eq!(
        *app.chat_background(),
        Preference {
            image_path: None,
            scope: Scope::All,
            empty_opacity: 24,
            session_opacity: 14,
            haze: false,
            translucent: false,
            sidebar_width: 256,
            sidebar_visible: true,
            last_models: Default::default(),
            permission: Default::default(),
            by_project: true,
            panel_width: 540,
            details_visible: false,
            editor: None,
        }
    );
    assert_eq!(app.background_image(), None);
    assert_eq!(app.settings_error(), None);
    assert_eq!(app.error(), None);
    assert!(!dir.path().join("preferences.json").exists());
}

#[tokio::test]
async fn s2_s3_s4_a_picked_image_and_the_options_persist_and_are_read_at_startup() {
    let dir = tempdir().unwrap();
    let source = tempdir().unwrap();
    let image = png(source.path(), "rocket.png");
    let mut app = boot(dir.path().to_path_buf()).await;

    update(&mut app, Message::BackgroundPicked(Some(image.clone()))).await;

    assert_eq!(app.settings_error(), None);
    assert!(!app.background_busy());
    let saved = PathBuf::from(app.chat_background().image_path.clone().unwrap());
    assert_eq!(saved.parent(), Some(dir.path().join("backgrounds").as_path()));
    assert_eq!(fs::read(&saved).unwrap(), fs::read(&image).unwrap());
    assert_eq!(app.background_image(), Some(saved.to_str().unwrap()));
    let json = |scope: &str, empty: u8, session: u8| {
        format!(
            r#"{{"imagePath":{},"scope":"{scope}","emptyOpacity":{empty},"sessionOpacity":{session},"haze":true,"translucentWindow":false,"sidebarWidth":256,"sidebarVisible":true}}"#,
            serde_json::to_string(saved.to_str().unwrap()).unwrap()
        )
    };
    assert_eq!(preferences(dir.path()), json("all", 24, 14));

    update(&mut app, Message::BackgroundScope(Scope::Empty)).await;
    assert_eq!(preferences(dir.path()), json("empty", 24, 14));
    update(&mut app, Message::EmptyOpacity(40)).await;
    update(&mut app, Message::SessionOpacity(0)).await;
    update(&mut app, Message::OpacityReleased).await;
    assert_eq!(preferences(dir.path()), json("empty", 40, 0));
    // No temporary file is left next to it.
    assert!(!dir.path().join("preferences.json.tmp").exists());

    let restarted = boot(dir.path().to_path_buf()).await;
    assert_eq!(
        *restarted.chat_background(),
        Preference {
            image_path: Some(saved.to_string_lossy().into_owned()),
            scope: Scope::Empty,
            empty_opacity: 40,
            session_opacity: 0,
            haze: true,
            translucent: false,
            sidebar_width: 256,
            sidebar_visible: true,
            last_models: Default::default(),
            permission: Default::default(),
            by_project: true,
            panel_width: 540,
            details_visible: false,
            editor: None,
        }
    );
    assert_eq!(restarted.background_image(), Some(saved.to_str().unwrap()));
    assert_eq!(restarted.settings_error(), None);
}

#[tokio::test]
async fn s4_an_invalid_file_gives_the_defaults_without_error() {
    for content in ["not json", "[1, 2]", "null", "\"all\"", ""] {
        let dir = tempdir().unwrap();
        fs::write(dir.path().join("preferences.json"), content).unwrap();

        let app = boot(dir.path().to_path_buf()).await;

        // But the permission level: the strictest one, since it cannot be read (HU #34).
        let expected = Preference {
            permission: talo_core::agents::PermissionLevel::AskFirst,
            ..Preference::default()
        };
        assert_eq!(*app.chat_background(), expected, "{content:?}");
        assert_eq!(app.settings_error(), None, "{content:?}");
        assert_eq!(app.error(), None, "{content:?}");
        // Left as it was.
        assert_eq!(preferences(dir.path()), content);
    }
}

#[tokio::test]
async fn s3_s4_fields_of_the_wrong_type_take_their_default_and_opacities_are_clamped() {
    let dir = tempdir().unwrap();
    fs::write(
        dir.path().join("preferences.json"),
        r#"{"imagePath":7,"scope":"everywhere","emptyOpacity":"40","sessionOpacity":null}"#,
    )
    .unwrap();
    assert_eq!(background::load(dir.path()), Preference::default());

    fs::write(
        dir.path().join("preferences.json"),
        r#"{"scope":"empty","emptyOpacity":120.4,"sessionOpacity":-3}"#,
    )
    .unwrap();
    let app = boot(dir.path().to_path_buf()).await;
    assert_eq!(app.chat_background().scope, Scope::Empty);
    assert_eq!(app.chat_background().empty_opacity, MAX_OPACITY);
    assert_eq!(app.chat_background().session_opacity, 0);

    fs::write(
        dir.path().join("preferences.json"),
        r#"{"emptyOpacity":12.5,"sessionOpacity":12.4}"#,
    )
    .unwrap();
    let preference = background::load(dir.path());
    assert_eq!((preference.empty_opacity, preference.session_opacity), (13, 12));
}

#[tokio::test]
async fn s3_the_sliders_stay_in_0_to_70_and_show_talos_intensity() {
    let dir = tempdir().unwrap();
    let mut app = boot(dir.path().to_path_buf()).await;

    update(&mut app, Message::EmptyOpacity(90)).await;
    update(&mut app, Message::SessionOpacity(71)).await;
    update(&mut app, Message::OpacityReleased).await;
    assert_eq!(app.chat_background().empty_opacity, 70);
    assert_eq!(app.chat_background().session_opacity, 70);
    assert_eq!(
        preferences(dir.path()),
        r#"{"imagePath":null,"scope":"all","emptyOpacity":70,"sessionOpacity":70,"haze":false,"translucentWindow":false,"sidebarWidth":256,"sidebarVisible":true}"#
    );

    assert_eq!(background::intensity(24), 34);
    assert_eq!(background::intensity(14), 20);
    assert_eq!(background::intensity(0), 0);
    assert_eq!(background::intensity(70), 100);
    assert_eq!(Scope::All.to_string(), "Before and during threads");
    assert_eq!(Scope::Empty.to_string(), "Only before messages");
}

#[tokio::test]
async fn s4_a_saved_image_that_no_longer_exists_gives_no_background_and_a_message() {
    let dir = tempdir().unwrap();
    let gone = dir.path().join("backgrounds/haze-gone.png");
    let content = format!(
        r#"{{"imagePath":{},"scope":"all","emptyOpacity":30,"sessionOpacity":10}}"#,
        serde_json::to_string(gone.to_str().unwrap()).unwrap()
    );
    fs::write(dir.path().join("preferences.json"), &content).unwrap();

    let app = boot(dir.path().to_path_buf()).await;

    assert_eq!(app.background_image(), None);
    assert_eq!(app.settings_error(), Some(MISSING));
    assert_eq!(
        MISSING,
        "The saved background image could not be found."
    );
    assert_eq!(app.chat_background().empty_opacity, 30);
    assert_eq!(preferences(dir.path()), content);
}

#[tokio::test]
async fn s7_an_unreadable_image_shows_the_error_and_leaves_the_preference_unchanged() {
    let dir = tempdir().unwrap();
    let source = tempdir().unwrap();
    // A PNG signature with nothing valid after it, and a file that is no image at all.
    let truncated = source.path().join("truncated.png");
    fs::write(&truncated, b"\x89PNG\r\n\x1a\nnot really").unwrap();
    let text = source.path().join("notes.jpg");
    fs::write(&text, b"hello").unwrap();
    let mut app = boot(dir.path().to_path_buf()).await;

    for path in [truncated, text, source.path().join("missing.webp")] {
        update(&mut app, Message::BackgroundPicked(Some(path.clone()))).await;

        let error = app.settings_error().unwrap_or_default();
        assert!(
            error.starts_with("Could not load the background image: ") && error.len() > 38,
            "{path:?}: {error}"
        );
        assert!(!app.background_busy());
        assert_eq!(*app.chat_background(), Preference::default());
        assert_eq!(app.background_image(), None);
        assert!(!dir.path().join("preferences.json").exists());
        assert!(!dir.path().join("backgrounds").exists());
    }

    // A good image afterwards clears the error.
    let good = png(source.path(), "good.png");
    update(&mut app, Message::BackgroundPicked(Some(good))).await;
    assert_eq!(app.settings_error(), None);
    assert!(app.background_image().is_some());
}

#[tokio::test]
async fn s2_remove_leaves_no_background_and_a_cancelled_pick_changes_nothing() {
    let dir = tempdir().unwrap();
    let source = tempdir().unwrap();
    let mut app = boot(dir.path().to_path_buf()).await;
    update(
        &mut app,
        Message::BackgroundPicked(Some(png(source.path(), "a.png"))),
    )
    .await;
    update(&mut app, Message::EmptyOpacity(50)).await;
    update(&mut app, Message::OpacityReleased).await;
    let before = preferences(dir.path());

    update(&mut app, Message::BackgroundPicked(None)).await;
    assert_eq!(preferences(dir.path()), before);
    assert!(!app.background_busy());

    update(&mut app, Message::RemoveBackground).await;
    assert_eq!(app.background_image(), None);
    assert_eq!(app.chat_background().image_path, None);
    assert_eq!(
        preferences(dir.path()),
        r#"{"imagePath":null,"scope":"all","emptyOpacity":50,"sessionOpacity":14,"haze":true,"translucentWindow":false,"sidebarWidth":256,"sidebarVisible":true}"#
    );
    assert_eq!(background::load(dir.path()).image_path, None);
}

#[tokio::test]
async fn s2_the_preview_switches_between_empty_chat_and_conversation() {
    let dir = tempdir().unwrap();
    let mut app = boot(dir.path().to_path_buf()).await;
    assert!(!app.preview_conversation());
    update(&mut app, Message::TogglePreview).await;
    assert!(app.preview_conversation());
    update(&mut app, Message::TogglePreview).await;
    assert!(!app.preview_conversation());
}

/// A writer that fails while `FAIL` is set, else writes like `background::save`.
static FAIL: AtomicBool = AtomicBool::new(true);

fn flaky_writer(data_dir: &Path, preference: &Preference) -> io::Result<()> {
    if FAIL.load(Ordering::SeqCst) {
        return Err(io::Error::other("disk full"));
    }
    background::save(data_dir, preference)
}

#[tokio::test]
async fn s4_a_preference_that_cannot_be_written_keeps_the_change_and_says_so() {
    let dir = tempdir().unwrap();
    let mut app = boot(dir.path().to_path_buf())
        .await
        .with_preference_writer(flaky_writer);

    update(&mut app, Message::BackgroundScope(Scope::Empty)).await;

    assert_eq!(app.settings_error(), Some(NOT_SAVED));
    assert_eq!(app.chat_background().scope, Scope::Empty);
    assert!(!dir.path().join("preferences.json").exists());

    // The next change that can be written clears it.
    FAIL.store(false, Ordering::SeqCst);
    update(&mut app, Message::SessionOpacity(20)).await;
    update(&mut app, Message::OpacityReleased).await;
    assert_eq!(app.settings_error(), None);
    assert_eq!(
        preferences(dir.path()),
        r#"{"imagePath":null,"scope":"empty","emptyOpacity":24,"sessionOpacity":20,"haze":false,"translucentWindow":false,"sidebarWidth":256,"sidebarVisible":true}"#
    );
}

#[test]
fn s4_save_fails_when_the_data_dir_is_a_regular_file() {
    let dir = tempdir().unwrap();
    let file = dir.path().join("not-a-dir");
    fs::write(&file, "x").unwrap();
    assert!(background::save(&file, &Preference::default()).is_err());
    assert_eq!(fs::read_to_string(&file).unwrap(), "x");
}

static WRITES: AtomicUsize = AtomicUsize::new(0);

fn counting_writer(data_dir: &Path, preference: &Preference) -> io::Result<()> {
    WRITES.fetch_add(1, Ordering::SeqCst);
    background::save(data_dir, preference)
}

#[tokio::test]
async fn s4_dragging_a_slider_writes_the_preference_once_on_release() {
    let dir = tempdir().unwrap();
    let mut app = boot(dir.path().to_path_buf())
        .await
        .with_preference_writer(counting_writer);

    for value in 25..=40 {
        update(&mut app, Message::EmptyOpacity(value)).await;
    }
    for value in (5..14).rev() {
        update(&mut app, Message::SessionOpacity(value)).await;
    }
    // The state follows every tick, but nothing is written until the release.
    assert_eq!(app.chat_background().empty_opacity, 40);
    assert_eq!(app.chat_background().session_opacity, 5);
    assert_eq!(WRITES.load(Ordering::SeqCst), 0);
    assert!(!dir.path().join("preferences.json").exists());

    update(&mut app, Message::OpacityReleased).await;

    assert_eq!(WRITES.load(Ordering::SeqCst), 1);
    assert_eq!(
        preferences(dir.path()),
        r#"{"imagePath":null,"scope":"all","emptyOpacity":40,"sessionOpacity":5,"haze":false,"translucentWindow":false,"sidebarWidth":256,"sidebarVisible":true}"#
    );
}

static COALESCED: AtomicUsize = AtomicUsize::new(0);

fn coalescing_writer(data_dir: &Path, preference: &Preference) -> io::Result<()> {
    COALESCED.fetch_add(1, Ordering::SeqCst);
    background::save(data_dir, preference)
}

#[tokio::test]
async fn r3_changes_during_a_write_are_written_once_right_after_it() {
    let dir = tempdir().unwrap();
    let mut app = boot(dir.path().to_path_buf())
        .await
        .with_preference_writer(coalescing_writer);

    // The first write starts (not finished yet); three changes arrive meanwhile.
    let first = app.update(Message::BackgroundScope(Scope::Empty));
    for message in [
        Message::EmptyOpacity(33),
        Message::OpacityReleased,
        Message::BackgroundScope(Scope::All),
    ] {
        let task = app.update(message);
        assert!(iced_runtime::task::into_stream(task).is_none(), "waits for the write");
    }
    run(&mut app, first).await;

    assert_eq!(COALESCED.load(Ordering::SeqCst), 2);
    assert_eq!(
        preferences(dir.path()),
        r#"{"imagePath":null,"scope":"all","emptyOpacity":33,"sessionOpacity":14,"haze":false,"translucentWindow":false,"sidebarWidth":256,"sidebarVisible":true}"#
    );
}

#[tokio::test]
async fn r3_closing_the_window_exits_at_once_when_nothing_is_pending() {
    let dir = tempdir().unwrap();
    let mut app = boot(dir.path().to_path_buf()).await;
    update(&mut app, Message::CloseRequested(iced::window::Id::unique())).await;
    assert!(app.exiting());
    assert!(!dir.path().join("preferences.json").exists());
}

#[tokio::test]
async fn r3_closing_the_window_waits_for_the_running_write() {
    let dir = tempdir().unwrap();
    let mut app = boot(dir.path().to_path_buf()).await;
    let write = app.update(Message::BackgroundScope(Scope::Empty));

    let close = app.update(Message::CloseRequested(iced::window::Id::unique()));
    assert!(!app.exiting(), "not before the write ends");
    run(&mut app, Task::batch([write, close])).await;

    assert!(app.exiting());
    assert_eq!(
        preferences(dir.path()),
        r#"{"imagePath":null,"scope":"empty","emptyOpacity":24,"sessionOpacity":14,"haze":false,"translucentWindow":false,"sidebarWidth":256,"sidebarVisible":true}"#
    );
}

#[tokio::test]
async fn r3_closing_the_window_writes_slider_changes_not_released_yet() {
    let dir = tempdir().unwrap();
    let mut app = boot(dir.path().to_path_buf()).await;
    update(&mut app, Message::SessionOpacity(9)).await;
    assert!(!dir.path().join("preferences.json").exists());

    let close = app.update(Message::CloseRequested(iced::window::Id::unique()));
    assert!(!app.exiting());
    run(&mut app, close).await;

    assert!(app.exiting());
    assert_eq!(
        preferences(dir.path()),
        r#"{"imagePath":null,"scope":"all","emptyOpacity":24,"sessionOpacity":9,"haze":false,"translucentWindow":false,"sidebarWidth":256,"sidebarVisible":true}"#
    );
}

/// Preferences saved before the options of #26: an image and no `haze`.
fn old_preferences(dir: &Path) -> PathBuf {
    let image = png(dir, "old.png");
    fs::write(
        dir.join("preferences.json"),
        format!(
            r#"{{"imagePath":{},"scope":"all","emptyOpacity":40,"sessionOpacity":10}}"#,
            serde_json::to_string(image.to_str().unwrap()).unwrap()
        ),
    )
    .unwrap();
    image
}

#[tokio::test]
async fn h26_ca7_old_preferences_with_an_image_show_no_haze_until_it_is_turned_on() {
    let dir = tempdir().unwrap();
    let image = old_preferences(dir.path());
    let mut app = boot(dir.path().to_path_buf()).await;
    update(&mut app, Message::ScaleFactor(1.0)).await;
    update(&mut app, Message::CardResized(iced::Size::new(40.0, 30.0))).await;
    update(&mut app, Message::SidebarResized(iced::Size::new(20.0, 30.0))).await;

    assert!(!app.chat_background().haze);
    assert!(!app.chat_background().translucent);
    assert!(!app.has_haze());
    assert_eq!(app.haze_key(), None);
    assert_eq!(app.sidebar_glow_key(), None);
    assert_eq!(app.haze_renders(), 0);
    assert_eq!(app.settings_error(), None);
    // The image is still there for Settings.
    assert_eq!(app.background_image(), image.to_str());

    update(&mut app, Message::HazeBackground(true)).await;
    assert!(app.has_haze());
    let key = app.haze_key().expect("the saved image, at once");
    assert_eq!(Some(key.image.as_str()), image.to_str());
    assert_eq!(key.layer.opacity, 40, "with its opacities");
    assert!(app.haze_image().is_some());
    assert!(boot(dir.path().to_path_buf()).await.has_haze(), "kept");

    update(&mut app, Message::HazeBackground(false)).await;
    assert!(!app.has_haze());
    assert_eq!(app.haze_key(), None);
    assert_eq!(app.background_image(), image.to_str(), "the image is kept");
    assert!(!boot(dir.path().to_path_buf()).await.has_haze());
}

#[tokio::test]
async fn h26_ca7_choosing_an_image_turns_the_haze_on() {
    let dir = tempdir().unwrap();
    let source = tempdir().unwrap();
    let mut app = boot(dir.path().to_path_buf()).await;
    assert!(!app.has_haze());
    update(&mut app, Message::HazeBackground(true)).await;
    assert!(!app.has_haze(), "nothing to show without an image");
    update(&mut app, Message::HazeBackground(false)).await;

    let image = png(source.path(), "a.png");
    update(&mut app, Message::BackgroundPicked(Some(image))).await;
    assert!(app.chat_background().haze);
    assert!(app.has_haze());
}

#[tokio::test]
async fn h26_ca7_translucent_window_is_only_saved_for_the_next_start() {
    let dir = tempdir().unwrap();
    let mut app = boot(dir.path().to_path_buf()).await;
    let fill = app.shell_fill();

    update(&mut app, Message::TranslucentWindow(true)).await;
    assert!(app.chat_background().translucent);
    assert_eq!(app.shell_fill(), fill, "the open window does not change");
    assert!(background::load(dir.path()).translucent);
    assert_eq!(
        talo_app::TRANSLUCENT_HINT,
        "Applies after restarting Talo"
    );

    update(&mut app, Message::TranslucentWindow(false)).await;
    assert!(!background::load(dir.path()).translucent);
}

#[test]
fn h26_ca7_options_of_the_wrong_type_are_off() {
    let dir = tempdir().unwrap();
    fs::write(
        dir.path().join("preferences.json"),
        r#"{"haze":"yes","translucentWindow":1}"#,
    )
    .unwrap();
    assert_eq!(background::load(dir.path()), Preference::default());
}
