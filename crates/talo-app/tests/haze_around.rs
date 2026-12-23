//! HU #20 CA6: the haze around the card. The sidebar glow (Talo's
//! `.talo-sidebar[data-has-haze]::before`), the translucent composer and the welcome colors
//! (`.haze-pane[data-has-haze] …`): their decisions and numbers, through `App::update` and
//! `talo_app::haze`, without a window.

mod common;

use std::fs;
use std::path::Path;

use common::{boot, run};
use iced::Size;
use image::{Rgb, RgbImage};
use talo_app::haze::{self, Target};
use talo_app::{App, Message, glass};
use talo_core::Core;
use talo_core::models::{MessageRole, MessageStatus};
use tempfile::{TempDir, tempdir};

fn close(actual: f32, expected: f32, tolerance: f32) -> bool {
    (actual - expected).abs() <= tolerance
}

#[test]
fn s6_the_glow_opacity_is_min_0_42_empty_times_1_25() {
    assert!(close(haze::glow_opacity(24), 0.30, 1e-6));
    assert!(close(haze::glow_opacity(30), 0.375, 1e-6));
    assert!(close(haze::glow_opacity(40), 0.42, 1e-6));
    assert!(close(haze::glow_opacity(70), 0.42, 1e-6));
    assert_eq!(haze::glow_opacity(0), 0.0);
}

#[test]
fn s6_the_glow_masks_are_talos_three_radial_gradients() {
    let h = 800.0;
    // `ellipse 13rem 18rem at 3rem 12rem, #000`: full at its center, half halfway to its edge.
    assert!(close(haze::glow_mask(48.0, 192.0, h), 1.0, 1e-4));
    assert!(close(haze::glow_mask(48.0, 48.0, h), 0.5, 1e-4));
    // `ellipse 14rem 19rem at 16rem 53%, 45 %` and `ellipse 12rem 14rem at 2rem 92%, 18 %`.
    assert!(close(haze::glow_mask(256.0, 0.53 * h, h), 0.45, 1e-4));
    assert!(close(haze::glow_mask(32.0, 0.92 * h, h), 0.18, 1e-4));
    // Outside every ellipse: nothing.
    assert_eq!(haze::glow_mask(340.0, 10.0, h), 0.0);
    // Where two overlap they add as masks do (source-over), never above 1.
    let both = haze::glow_mask(150.0, 330.0, h);
    assert!(both > 0.0 && both <= 1.0);
}

#[test]
fn s6_welcome_and_composer_numbers() {
    // The 165deg gradient of 98 % (at 10 %) to 65 % (at 90 %) `foreground`, at its middle:
    // iced text has no gradient fill, so each letter gets the gradient's middle.
    assert!(close(haze::welcome_accent_alpha(), 0.815, 1e-6));
    // An sRGB opacity as iced's linear blending needs it over a dark color: 1 − (1 − a)^2.2.
    assert!(close(haze::linear_alpha(0.18), 0.3536, 1e-3));
    assert_eq!(haze::linear_alpha(0.0), 0.0);
    assert_eq!(haze::linear_alpha(1.0), 1.0);
}

fn glow_key(translucent: bool, opacity: u8) -> haze::Key {
    let mut key = haze::Key::new(
        "flat.png",
        Target::Sidebar,
        Size::new(224.0, 1200.0),
        1.0,
        haze::Layer {
            session: false,
            transcript: false,
            opacity,
        },
        iced::Color::from_rgb8(20, 22, 26),
        true,
    )
    .unwrap();
    key.translucent = translucent;
    key
}

#[test]
fn s6_the_glow_render_fades_from_the_masks_to_the_sidebar() {
    let source = RgbImage::from_pixel(300, 200, Rgb([220, 40, 40]));

    let solid = haze::render(&source, &glow_key(false, 24));
    assert_eq!(solid.dimensions(), (224, 1200));
    assert!(solid.pixels().all(|p| p.0[3] == 255), "opaque over the solid sidebar");
    // Near the first mask's center the red glow shows; outside every mask it is the sidebar.
    let glow = solid.get_pixel(48, 192).0;
    assert!(glow[0] > 20 + 10 && glow[1] <= 22, "{glow:?}");
    assert!(f32::from(glow[0]) < 20.0 + (255.0 - 20.0) * 0.42, "at most 42 %: {glow:?}");
    assert_eq!(solid.get_pixel(220, 0).0, [20, 22, 26, 255]);

    // Opacity 0: only the sidebar.
    let none = haze::render(&source, &glow_key(false, 0));
    assert!(none.pixels().all(|p| p.0 == [20, 22, 26, 255]));

    // Over the glass: translucent, transparent outside the masks.
    let glass = haze::render(&source, &glow_key(true, 24));
    assert_eq!(glass.get_pixel(220, 0).0[3], 0);
    assert!(glass.get_pixel(48, 192).0[3] > 0);
}

/// A data dir with a saved image and a conversation with messages.
async fn data(scope: &str, image: bool) -> (TempDir, String) {
    let dir = tempdir().unwrap();
    let core = Core::initialize(dir.path().to_path_buf()).unwrap();
    let chat = core
        .create_conversation(None, "Con mensajes".into(), None)
        .await
        .unwrap();
    core.create_message(chat.id.clone(), MessageRole::User, "hola".into(), MessageStatus::Completed)
        .await
        .unwrap();
    let path = dir.path().join("haze.png");
    if image {
        RgbImage::from_pixel(32, 24, Rgb([200, 80, 40]))
            .save(&path)
            .unwrap();
    }
    write_preference(dir.path(), &path, scope);
    (dir, chat.id)
}

fn write_preference(dir: &Path, image: &Path, scope: &str) {
    fs::write(
        dir.join("preferences.json"),
        format!(
            r#"{{"imagePath":{},"scope":"{scope}","emptyOpacity":30,"sessionOpacity":14,"haze":true}}"#,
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
async fn s6_the_haze_around_applies_whenever_an_image_is_shown() {
    // Talo's `data-has-haze` is "there is an image": also in a conversation with scope `empty`.
    let (dir, chat) = data("empty", true).await;
    let mut app = boot(dir.path().to_path_buf()).await;
    assert!(app.has_haze());
    update(&mut app, Message::Open(chat)).await;
    assert!(app.has_haze());
    assert_eq!(app.haze_key(), None, "no card haze there…");
    update(&mut app, Message::ScaleFactor(2.0)).await;
    update(&mut app, Message::SidebarResized(Size::new(224.0, 400.0))).await;
    let key = app.sidebar_glow_key().expect("…but the glow stays");
    assert_eq!((key.target, key.width, key.height), (Target::Sidebar, 448, 800));
    assert_eq!(key.layer.opacity, 30, "always the empty-chat opacity");
    assert!(!key.translucent);
    assert!(app.sidebar_glow_image().is_some());

    update(&mut app, Message::RemoveBackground).await;
    assert!(!app.has_haze());
    assert_eq!(app.sidebar_glow_key(), None);
}

#[tokio::test]
async fn s6_no_haze_around_without_an_image_or_when_it_is_missing() {
    let (dir, _) = data("all", false).await;
    let mut app = boot(dir.path().to_path_buf()).await;
    assert!(!app.has_haze(), "the saved image is missing");
    update(&mut app, Message::ScaleFactor(1.0)).await;
    update(&mut app, Message::SidebarResized(Size::new(224.0, 400.0))).await;
    assert_eq!(app.sidebar_glow_key(), None);

    let empty = tempdir().unwrap();
    assert!(!boot(empty.path().to_path_buf()).await.has_haze());
}

#[tokio::test]
async fn s6_over_the_glass_the_glow_is_translucent_and_follows_the_sidebar_width() {
    let (dir, _) = data("all", true).await;
    let mut app = boot(dir.path().to_path_buf())
        .await
        .with_backdrop(glass::Backdrop::Glass);
    update(&mut app, Message::ScaleFactor(1.0)).await;
    update(&mut app, Message::SidebarResized(Size::new(224.0, 400.0))).await;
    assert!(app.sidebar_glow_key().unwrap().translucent);

    update(&mut app, Message::SidebarResized(Size::new(48.0, 400.0))).await;
    assert_eq!(app.sidebar_glow_key().unwrap().width, 48);
    assert!(app.sidebar_glow_image().is_some());
}
