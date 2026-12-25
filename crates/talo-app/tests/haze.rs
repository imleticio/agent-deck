//! HU #20 CA5 and CA7: the haze of the central card and of the Settings preview. The pixel
//! operations are checked against Talo's `index.css` numbers (`.gradient-blur-background` and its
//! layers, the CSS `saturate()`/`brightness()` matrices), the layer decision and the cache through
//! `App::update`, without a window (tests send the sizes the sensors would report).

mod common;

use std::fs;
use std::path::Path;

use common::{boot, run};
use iced::{Color, Size, Task};
use image::{Rgb, RgbImage};
use talo_app::background::{Preference, Scope};
use talo_app::haze::{self, Key, Layer, Target};
use talo_app::{App, Message};
use talo_core::Core;
use talo_core::models::{MessageRole, MessageStatus};
use tempfile::{TempDir, tempdir};

const BACKGROUND: [u8; 3] = [10, 12, 16];

fn close(actual: f32, expected: f32, tolerance: f32) -> bool {
    (actual - expected).abs() <= tolerance
}

fn assert_rgb(actual: [f32; 3], expected: [f32; 3]) {
    for channel in 0..3 {
        assert!(
            close(actual[channel] * 255.0, expected[channel], 2.0),
            "{actual:?} × 255 vs {expected:?}"
        );
    }
}

#[test]
fn s5_the_masks_and_gradients_follow_talos_stops() {
    // --gradient-blur-mask: #000 0 30%, 94% 38%, 72% 46%, 42% 54%, 16% 66%, 4% 78%, transparent 90%.
    for (t, value) in [
        (0.0, 1.0),
        (0.3, 1.0),
        (0.38, 0.94),
        (0.42, 0.83),
        (0.54, 0.42),
        (0.66, 0.16),
        (0.78, 0.04),
        (0.84, 0.02),
        (0.9, 0.0),
        (1.0, 0.0),
    ] {
        assert!(close(haze::mask(t), value, 1e-4), "mask({t}) = {}", haze::mask(t));
    }
    // --gradient-blur-soft-mask: transparent 18%, #000 60%; strong: transparent 28%, #000 76%.
    for (t, soft, strong) in [
        (0.0, 0.0, 0.0),
        (0.18, 0.0, 0.0),
        (0.39, 0.5, 0.2292),
        (0.52, 0.8095, 0.5),
        (0.6, 1.0, 0.6667),
        (0.76, 1.0, 1.0),
        (1.0, 1.0, 1.0),
    ] {
        assert!(close(haze::soft_mask(t), soft, 1e-3), "soft({t})");
        assert!(close(haze::strong_mask(t), strong, 1e-3), "strong({t})");
    }
    // --gradient-blur-overlay: `background` at 0 → 16%, 12% at 38%, 48% at 55%, 78% from 75%.
    for (t, alpha) in [
        (0.0, 0.0),
        (0.16, 0.0),
        (0.27, 0.06),
        (0.38, 0.12),
        (0.55, 0.48),
        (0.75, 0.78),
        (1.0, 0.78),
    ] {
        assert!(close(haze::overlay(t), alpha, 1e-4), "overlay({t})");
    }
    // `.dark .chat-page[data-has-transcript]::before`: 48% → 32% at 55% → 12%; light 68/46/18.
    for (t, dark, light) in [(0.0, 0.48, 0.68), (0.55, 0.32, 0.46), (1.0, 0.12, 0.18)] {
        assert!(close(haze::transcript(t, true), dark, 1e-4), "dark({t})");
        assert!(close(haze::transcript(t, false), light, 1e-4), "light({t})");
    }
}

#[test]
fn s5_scanlines_are_1_css_px_every_3() {
    let rows = |scale| (0..7).map(|row| haze::scanline(row, scale)).collect::<Vec<_>>();
    assert_eq!(rows(1.0), [true, false, false, true, false, false, true]);
    assert_eq!(rows(2.0), [true, true, false, false, false, false, true]);
}

#[test]
fn s5_the_image_offset_is_clamp_48px_14vh_180px() {
    assert_eq!(haze::image_offset(200.0), 48.0);
    assert!(close(haze::image_offset(720.0), 100.8, 1e-3));
    assert_eq!(haze::image_offset(1500.0), 180.0);
}

#[test]
fn s5_saturate_and_brightness_match_the_css_filter_matrices() {
    let rgb = |r: u8, g: u8, b: u8| [r, g, b].map(|v| f32::from(v) / 255.0);
    // Expected values from the Filter Effects spec matrices, clamped after each function.
    assert_rgb(haze::filter(rgb(128, 64, 192), 1.6, 1.3), [198.5, 65.38, 255.0]);
    assert_rgb(haze::filter(rgb(128, 64, 192), 1.6, 0.95), [145.06, 47.78, 242.25]);
    assert_rgb(haze::filter(rgb(200, 80, 40), 1.6, 1.3), [255.0, 86.31, 3.11]);
    assert_rgb(haze::filter(rgb(255, 0, 0), 1.6, 0.95), [242.25, 0.0, 0.0]);
    // Gray stays gray: saturate does nothing to it.
    assert_rgb(haze::filter(rgb(128, 128, 128), 1.6, 1.3), [165.75, 165.75, 165.75]);
}

#[test]
fn s5_cover_fills_the_box_centered_and_raised_by_the_offset() {
    // Wider image: height fits, centered horizontally, raised by the offset.
    assert_eq!(
        haze::cover((200, 100), (100, 100), 10.0),
        haze::Cover {
            scale: 1.0,
            left: -50.0,
            top: -10.0
        }
    );
    // Taller image, scaled up 2×: width fits; `center calc(50% - 10px)`.
    assert_eq!(
        haze::cover((50, 100), (100, 100), 10.0),
        haze::Cover {
            scale: 2.0,
            left: 0.0,
            top: -60.0
        }
    );
}

#[test]
fn s5_the_blur_keeps_flat_areas_and_spreads_a_point_like_a_gaussian() {
    let (width, height) = (41, 41);
    let mut flat = vec![[0.25, 0.5, 0.75]; width * height];
    haze::gaussian_blur(&mut flat, width, height, 4.0);
    assert!(flat.iter().all(|p| p.iter().zip([0.25, 0.5, 0.75]).all(|(a, b)| close(*a, b, 1e-4))));

    let mut point = vec![[0.0; 3]; width * height];
    point[20 * width + 20] = [1.0; 3];
    let sigma = 4.0;
    haze::gaussian_blur(&mut point, width, height, sigma);
    let total: f32 = point.iter().map(|p| p[0]).sum();
    assert!(close(total, 1.0, 1e-3), "energy {total}");
    // Spread along a row through the center: variance close to sigma².
    let row: Vec<f32> = (0..width).map(|x| point[20 * width + x][0]).collect();
    let mass: f32 = row.iter().sum();
    let variance: f32 = row
        .iter()
        .enumerate()
        .map(|(x, v)| v * (x as f32 - 20.0).powi(2))
        .sum::<f32>()
        / mass;
    assert!(close(variance, sigma * sigma, sigma * sigma * 0.15), "variance {variance}");
    // Symmetric.
    assert!(close(row[16], row[24], 1e-5));
    // The center is far below 1: the point was spread.
    assert!(point[20 * width + 20][0] < 0.05);
}

fn card_key(width: u32, height: u32, layer: Layer) -> Key {
    Key::new(
        "flat.png",
        Target::Card,
        Size::new(width as f32, height as f32),
        1.0,
        layer,
        Color::from_rgb8(BACKGROUND[0], BACKGROUND[1], BACKGROUND[2]),
        true,
    )
    .unwrap()
}

/// `mix(a, b, t)` per channel in sRGB 0–255.
fn mix(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [0, 1, 2].map(|i| a[i] + (b[i] - a[i]) * t)
}

#[test]
fn s5_render_composes_the_layers_over_background_with_the_opacity_folded_in() {
    let source = RgbImage::from_pixel(64, 48, Rgb([128, 64, 192]));
    let bg = BACKGROUND.map(f32::from);
    let filtered = |brightness| {
        haze::filter([128.0, 64.0, 192.0].map(|v| v / 255.0), 1.6, brightness).map(|v| v * 255.0)
    };
    let pixel = |image: &image::RgbaImage, y: u32| {
        let p = image.get_pixel(10, y).0;
        assert_eq!(p[3], 255, "opaque, composited over `background`");
        [p[0], p[1], p[2]].map(f32::from)
    };
    let near = |a: [f32; 3], b: [f32; 3]| a.iter().zip(b).all(|(a, b)| close(*a, b, 2.0));

    // Empty chat: saturate(1.6) brightness(1.3) at opacity 24 %, under the full mask.
    let empty = Layer {
        session: false,
        transcript: false,
        opacity: 24,
    };
    let image = haze::render(&source, &card_key(100, 200, empty));
    assert_eq!(image.dimensions(), (100, 200));
    let row1 = pixel(&image, 1); // t < 16 %: no overlay; row 1 has no scanline.
    assert!(near(row1, mix(bg, filtered(1.3), 0.24)), "{row1:?}");
    // Row 0 has a scanline: `background` at 18 % under the filter.
    let lined = mix([128.0, 64.0, 192.0], bg, 0.18).map(|v| v / 255.0);
    let expected = mix(bg, haze::filter(lined, 1.6, 1.3).map(|v| v * 255.0), 0.24);
    assert!(near(pixel(&image, 0), expected), "{:?}", pixel(&image, 0));
    // From 90 % down the mask is transparent: exactly `background`.
    assert_eq!(pixel(&image, 195), bg);

    // Opacity 0: nothing but `background`.
    let none = haze::render(&source, &card_key(100, 200, Layer { opacity: 0, ..empty }));
    assert!(none.pixels().all(|p| p.0 == [10, 12, 16, 255]));

    // Conversation: brightness(0.95), 14 %, then the transcript gradient (48 % at the top).
    let session = Layer {
        session: true,
        transcript: true,
        opacity: 14,
    };
    let image = haze::render(&source, &card_key(100, 200, session));
    let expected = mix(mix(bg, filtered(0.95), 0.14), bg, haze::transcript(1.5 / 200.0, true));
    assert!(near(pixel(&image, 1), expected), "{:?}", pixel(&image, 1));
}

#[test]
fn s5_the_layer_follows_the_scope_and_whether_the_chat_has_messages() {
    let all = Preference {
        image_path: Some("a.png".into()),
        ..Preference::default()
    };
    let empty_scope = Preference {
        scope: Scope::Empty,
        ..all.clone()
    };
    assert_eq!(haze::layer(&all, false, true, false), None, "no image");
    assert_eq!(
        haze::layer(&all, true, true, false),
        Some(Layer {
            session: false,
            transcript: false,
            opacity: 24
        })
    );
    assert_eq!(
        haze::layer(&all, true, false, true),
        Some(Layer {
            session: true,
            transcript: true,
            opacity: 14
        })
    );
    assert_eq!(haze::layer(&empty_scope, true, false, true), None);
    assert_eq!(
        haze::layer(&empty_scope, true, true, false).map(|layer| layer.opacity),
        Some(24)
    );
}

#[test]
fn s5_s7_the_key_is_the_physical_size_and_an_empty_box_has_none() {
    let layer = Layer {
        session: false,
        transcript: false,
        opacity: 24,
    };
    let key = Key::new(
        "a.png",
        Target::Card,
        Size::new(400.4, 300.0),
        2.0,
        layer,
        Color::BLACK,
        true,
    )
    .unwrap();
    assert_eq!((key.width, key.height, key.scale), (801, 600, 200));
    assert_eq!(
        Key::new("a.png", Target::Card, Size::new(0.0, 300.0), 2.0, layer, Color::BLACK, true),
        None
    );
}

/// A data dir whose preference points at a saved 32×24 PNG, plus a conversation with messages.
async fn data_with_image() -> (TempDir, String) {
    let dir = tempdir().unwrap();
    let core = Core::initialize(dir.path().to_path_buf()).unwrap();
    let chat = core
        .create_conversation(None, "Con mensajes".into(), None)
        .await
        .unwrap();
    for (role, content) in [(MessageRole::User, "hola"), (MessageRole::Assistant, "qué tal")] {
        core.create_message(chat.id.clone(), role, content.into(), MessageStatus::Completed)
            .await
            .unwrap();
    }
    let image = dir.path().join("haze.png");
    RgbImage::from_pixel(32, 24, Rgb([200, 80, 40]))
        .save(&image)
        .unwrap();
    write_preference(dir.path(), &image, "all");
    (dir, chat.id)
}

fn write_preference(dir: &Path, image: &Path, scope: &str) {
    fs::write(
        dir.join("preferences.json"),
        format!(
            r#"{{"imagePath":{},"scope":"{scope}","emptyOpacity":24,"sessionOpacity":14,"haze":true}}"#,
            serde_json::to_string(image.to_str().unwrap()).unwrap()
        ),
    )
    .unwrap();
}

async fn update(app: &mut App, message: Message) {
    let task = app.update(message);
    run(app, task).await;
}

#[tokio::test]
async fn s5_the_card_haze_is_rendered_for_its_size_and_follows_the_chat() {
    let (dir, chat) = data_with_image().await;
    let mut app = boot(dir.path().to_path_buf()).await;
    assert_eq!(app.haze_key(), None, "no size yet");

    update(&mut app, Message::ScaleFactor(2.0)).await;
    update(&mut app, Message::CardResized(Size::new(120.0, 90.0))).await;

    let key = app.haze_key().expect("a key for the draft");
    assert_eq!((key.target, key.width, key.height), (Target::Card, 240, 180));
    assert_eq!(
        key.layer,
        Layer {
            session: false,
            transcript: false,
            opacity: 24
        }
    );
    assert!(app.haze_image().is_some(), "rendered");
    assert_eq!(app.haze_renders(), 2, "the draft's, and that of a conversation");

    // The same inputs again: nothing is computed again.
    update(&mut app, Message::CardResized(Size::new(120.0, 90.0))).await;
    assert_eq!(app.haze_renders(), 2);

    // A conversation with messages: the session variant with the transcript gradient.
    update(&mut app, Message::Open(chat)).await;
    let key = app.haze_key().unwrap();
    assert_eq!(
        key.layer,
        Layer {
            session: true,
            transcript: true,
            opacity: 14
        }
    );
    assert!(app.haze_image().is_some());
    assert_eq!(app.haze_renders(), 2);

    // Settings over it: no chat page, so no transcript gradient.
    update(&mut app, Message::OpenSettings).await;
    assert!(!app.haze_key().unwrap().layer.transcript);

    // Back to the draft: the empty variant is still cached.
    update(&mut app, Message::NewConversation).await;
    assert!(!app.haze_key().unwrap().layer.session);
    assert!(app.haze_image().is_some());
    assert_eq!(app.haze_renders(), 3, "only the Settings variant was new");

    // Removing the image: no haze.
    update(&mut app, Message::RemoveBackground).await;
    assert_eq!(app.haze_key(), None);
    assert!(app.haze_image().is_none());
}

#[tokio::test]
async fn s19_the_haze_of_a_conversation_is_ready_before_its_first_message() {
    let (dir, chat) = data_with_image().await;
    let mut app = boot(dir.path().to_path_buf()).await;
    update(&mut app, Message::ScaleFactor(1.0)).await;
    for width in [120.0, 90.0] {
        update(&mut app, Message::CardResized(Size::new(width, 60.0))).await;
    }
    let draft = app.card_haze_shown().cloned().expect("the draft has its own");

    let renders = app.haze_renders();

    update(&mut app, Message::Open(chat)).await;
    assert!(app.haze_key().unwrap().layer.session);
    assert!(app.haze_image().is_some_and(|haze| *haze != draft));
    assert_eq!(app.haze_renders(), renders, "it was there: it darkens at once");

    update(&mut app, Message::NewConversation).await;
    assert_eq!(app.haze_image(), Some(&draft), "and back");
    assert_eq!(app.haze_renders(), renders);
}

#[tokio::test]
async fn s5_with_scope_empty_a_conversation_with_messages_has_no_haze() {
    let (dir, chat) = data_with_image().await;
    let image = dir.path().join("haze.png");
    write_preference(dir.path(), &image, "empty");
    let mut app = boot(dir.path().to_path_buf()).await;
    update(&mut app, Message::ScaleFactor(1.0)).await;
    update(&mut app, Message::CardResized(Size::new(64.0, 64.0))).await;
    assert!(app.haze_image().is_some(), "the draft has it");

    update(&mut app, Message::Open(chat)).await;
    assert_eq!(app.haze_key(), None);
    assert!(app.haze_image().is_none());
}

#[tokio::test]
async fn s7_resizes_are_debounced_so_only_the_last_size_is_rendered() {
    let (dir, _) = data_with_image().await;
    let mut app = boot(dir.path().to_path_buf()).await;
    update(&mut app, Message::ScaleFactor(1.0)).await;

    let tasks: Vec<Task<Message>> = [50.0, 60.0, 70.0, 80.0]
        .into_iter()
        .map(|width| app.update(Message::CardResized(Size::new(width, 40.0))))
        .collect();
    run(&mut app, Task::batch(tasks)).await;

    assert_eq!(app.haze_renders(), 2, "the draft's, and that of a conversation");
    assert_eq!(app.haze_key().map(|key| key.width), Some(80));
    assert!(app.haze_image().is_some());
}

#[tokio::test]
async fn s2_s5_the_settings_preview_renders_the_same_haze_at_its_size() {
    let (dir, _) = data_with_image().await;
    let mut app = boot(dir.path().to_path_buf()).await;
    update(&mut app, Message::ScaleFactor(2.0)).await;
    update(&mut app, Message::OpenSettings).await;
    update(&mut app, Message::PreviewResized(Size::new(300.0, 174.0))).await;

    let key = app.preview_haze_key().unwrap();
    assert_eq!((key.target, key.width, key.height), (Target::Preview, 600, 348));
    assert_eq!(
        key.layer,
        Layer {
            session: false,
            transcript: false,
            opacity: 24
        }
    );
    assert!(app.preview_haze_image().is_some());

    update(&mut app, Message::TogglePreview).await;
    assert_eq!(
        app.preview_haze_key().unwrap().layer,
        Layer {
            session: true,
            transcript: false,
            opacity: 14
        }
    );
    assert!(app.preview_haze_image().is_some());

    update(&mut app, Message::BackgroundScope(Scope::Empty)).await;
    assert_eq!(app.preview_haze_key(), None);
}

/// The first message `task` produces (its debounce timer or its render).
async fn first_message(task: Task<Message>) -> Message {
    use iced::futures::StreamExt;
    let mut stream = iced_runtime::task::into_stream(task).expect("a task");
    loop {
        if let Some(iced_runtime::Action::Output(message)) = stream.next().await {
            return message;
        }
    }
}

#[tokio::test]
async fn s7_one_render_at_a_time_per_target_and_the_latest_size_follows() {
    let (dir, _) = data_with_image().await;
    let mut app = boot(dir.path().to_path_buf()).await;
    update(&mut app, Message::ScaleFactor(1.0)).await;

    // The debounce of the first size ends: its render starts (not run yet).
    let due = first_message(app.update(Message::CardResized(Size::new(50.0, 40.0)))).await;
    let render_a = app.update(due);
    // A new size meanwhile waits: nothing starts while the first render runs.
    let task = app.update(Message::CardResized(Size::new(70.0, 40.0)));
    assert!(iced_runtime::task::into_stream(task).is_none(), "no second render");

    // The first render ends: the latest size is rendered next.
    run(&mut app, render_a).await;
    assert_eq!(app.haze_renders(), 3);
    assert_eq!(app.haze_key().map(|key| key.width), Some(70));
    assert!(app.haze_image().is_some());
}

#[tokio::test]
async fn r4_while_a_new_opacity_renders_the_previous_haze_stays_shown() {
    let (dir, _) = data_with_image().await;
    let mut app = boot(dir.path().to_path_buf()).await;
    update(&mut app, Message::ScaleFactor(1.0)).await;
    update(&mut app, Message::CardResized(Size::new(60.0, 40.0))).await;
    update(&mut app, Message::OpenSettings).await;
    update(&mut app, Message::PreviewResized(Size::new(60.0, 30.0))).await;
    assert!(app.haze_image().is_some() && app.preview_haze_image().is_some());

    // A slider tick: the new opacity is not rendered yet (its debounce has not run).
    let _pending = app.update(Message::EmptyOpacity(50));
    assert!(app.haze_image().is_none());
    assert!(app.preview_haze_image().is_none());
    assert!(app.card_haze_shown().is_some(), "the card keeps its previous haze");
    assert!(app.preview_haze_shown().is_some(), "the preview keeps its previous haze");
}

#[tokio::test]
async fn r3_an_image_that_cannot_be_decoded_shows_the_error_once_and_is_not_retried() {
    let dir = tempdir().unwrap();
    let bad = dir.path().join("bad.png");
    fs::write(&bad, b"\x89PNG\r\n\x1a\nbroken").unwrap();
    write_preference(dir.path(), &bad, "all");

    let mut app = boot(dir.path().to_path_buf()).await;

    let error = app.settings_error().unwrap_or_default().to_owned();
    assert!(error.starts_with("Could not load the background image: "), "{error}");
    // Nothing else is started for it, whatever happens next.
    for message in [
        Message::ScaleFactor(1.0),
        Message::CardResized(Size::new(60.0, 40.0)),
        Message::OpenSettings,
    ] {
        let task = app.update(message);
        assert!(iced_runtime::task::into_stream(task).is_none());
    }
    assert_eq!(app.haze_renders(), 0);
}

#[tokio::test]
async fn r3_a_render_that_fails_stays_pending_and_is_not_retried() {
    let (dir, _) = data_with_image().await;
    let mut app = boot(dir.path().to_path_buf()).await;
    update(&mut app, Message::ScaleFactor(1.0)).await;
    let due = first_message(app.update(Message::CardResized(Size::new(60.0, 40.0)))).await;
    let Message::HazeDue(key) = due.clone() else {
        panic!("expected HazeDue, got {due:?}");
    };
    let _render = app.update(due);

    let task = app.update(Message::HazeRendered(key, None));

    assert!(iced_runtime::task::into_stream(task).is_none());
    assert!(app.haze_image().is_none());
    assert_eq!(app.haze_renders(), 0);
    let again = app.update(Message::CardResized(Size::new(60.0, 40.0)));
    assert!(iced_runtime::task::into_stream(again).is_none(), "not retried");
}

#[tokio::test]
async fn r3_a_late_decode_of_a_replaced_image_is_ignored() {
    let (dir, _) = data_with_image().await;
    let mut app = boot(dir.path().to_path_buf()).await;
    update(&mut app, Message::ScaleFactor(1.0)).await;

    update(
        &mut app,
        Message::HazeSource {
            path: "/old/background.png".into(),
            result: Err("gone".into()),
        },
    )
    .await;
    assert_eq!(app.settings_error(), None);

    update(
        &mut app,
        Message::HazeSource {
            path: "/old/background.png".into(),
            result: Ok(std::sync::Arc::new(RgbImage::new(2, 2))),
        },
    )
    .await;
    update(&mut app, Message::CardResized(Size::new(60.0, 40.0))).await;
    assert!(app.haze_image().is_some());
    assert_eq!(app.haze_renders(), 2);
}
