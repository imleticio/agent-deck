//! HU #20 (CA1–CA4, CA7 errors): the Settings screen and the chat background preference, through
//! `App::update` and `talo_app::background`, on temporary data folders, without a window. The
//! native file dialog cannot run headless, so tests send its result (`Message::BackgroundPicked`).

mod common;

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use common::{boot, run};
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
async fn s1_settings_opens_in_the_card_and_chat_new_chat_or_a_conversation_go_back() {
    let dir = tempdir().unwrap();
    let core = Core::initialize(dir.path().to_path_buf()).unwrap();
    let chat = core
        .create_conversation(None, "Ideas".into(), None)
        .await
        .unwrap();
    let mut app = boot(dir.path().to_path_buf()).await;
    assert_eq!(app.screen(), Screen::Chat);

    // `Chat` goes back to what was open (here the startup draft).
    update(&mut app, Message::OpenSettings).await;
    assert_eq!(app.screen(), Screen::Settings);
    update(&mut app, Message::ShowChat).await;
    assert_eq!(app.screen(), Screen::Chat);
    assert!(app.draft().is_some());

    // A conversation goes back to the chat with it open.
    update(&mut app, Message::OpenSettings).await;
    update(&mut app, Message::Open(chat.id.clone())).await;
    assert_eq!(app.screen(), Screen::Chat);
    assert_eq!(app.selected(), Some(chat.id.as_str()));

    // `Chat` keeps the open conversation; `New chat` opens a draft.
    update(&mut app, Message::OpenSettings).await;
    update(&mut app, Message::ShowChat).await;
    assert_eq!(app.selected(), Some(chat.id.as_str()));
    update(&mut app, Message::OpenSettings).await;
    update(&mut app, Message::NewConversation).await;
    assert_eq!(app.screen(), Screen::Chat);
    assert!(app.draft().is_some());
    assert_eq!(app.selected(), None);

    // Folded, the same `Settings` icon opens it.
    update(&mut app, Message::ToggleSidebar).await;
    update(&mut app, Message::OpenSettings).await;
    assert_eq!(app.screen(), Screen::Settings);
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
            r#"{{"imagePath":{},"scope":"{scope}","emptyOpacity":{empty},"sessionOpacity":{session}}}"#,
            serde_json::to_string(saved.to_str().unwrap()).unwrap()
        )
    };
    assert_eq!(preferences(dir.path()), json("all", 24, 14));

    update(&mut app, Message::BackgroundScope(Scope::Empty)).await;
    assert_eq!(preferences(dir.path()), json("empty", 24, 14));
    update(&mut app, Message::EmptyOpacity(40)).await;
    update(&mut app, Message::SessionOpacity(0)).await;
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

        assert_eq!(*app.chat_background(), Preference::default(), "{content:?}");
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
    assert_eq!(app.chat_background().empty_opacity, 70);
    assert_eq!(app.chat_background().session_opacity, 70);
    assert_eq!(
        preferences(dir.path()),
        r#"{"imagePath":null,"scope":"all","emptyOpacity":70,"sessionOpacity":70}"#
    );

    assert_eq!(background::intensity(24), 34);
    assert_eq!(background::intensity(14), 20);
    assert_eq!(background::intensity(0), 0);
    assert_eq!(background::intensity(70), 100);
    assert_eq!(Scope::All.to_string(), "Before and during conversations");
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
    let before = preferences(dir.path());

    update(&mut app, Message::BackgroundPicked(None)).await;
    assert_eq!(preferences(dir.path()), before);
    assert!(!app.background_busy());

    update(&mut app, Message::RemoveBackground).await;
    assert_eq!(app.background_image(), None);
    assert_eq!(app.chat_background().image_path, None);
    assert_eq!(
        preferences(dir.path()),
        r#"{"imagePath":null,"scope":"all","emptyOpacity":50,"sessionOpacity":14}"#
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

#[tokio::test]
async fn s4_a_preference_that_cannot_be_written_keeps_the_change_and_says_so() {
    let dir = tempdir().unwrap();
    let mut app = boot(dir.path().to_path_buf()).await;
    let mode = fs::metadata(dir.path()).unwrap().permissions().mode();
    fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o555)).unwrap();

    update(&mut app, Message::EmptyOpacity(30)).await;

    fs::set_permissions(dir.path(), fs::Permissions::from_mode(mode)).unwrap();
    assert_eq!(app.settings_error(), Some(NOT_SAVED));
    assert_eq!(app.chat_background().empty_opacity, 30);
    assert!(!dir.path().join("preferences.json").exists());

    // The next change that can be written clears it.
    update(&mut app, Message::SessionOpacity(20)).await;
    assert_eq!(app.settings_error(), None);
    assert_eq!(
        preferences(dir.path()),
        r#"{"imagePath":null,"scope":"all","emptyOpacity":30,"sessionOpacity":20}"#
    );
}
