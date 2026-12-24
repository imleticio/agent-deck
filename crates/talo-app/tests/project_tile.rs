//! The circle of a project (HU #7): its repository's icon, or its letter and its color.

mod common;

use std::fs;
use std::path::Path;
use std::process::Command;

use common::claude::{fake, send};
use common::{boot, window::Window};
use iced::{Color, Size};
use talo_app::project_tile::{colors, find, hue, letter};
use talo_app::theme::{DARK, LIGHT, Mode, Palette};
use talo_app::{App, projects};
use talo_core::Core;
use talo_core::models::ProjectFolder;
use tempfile::tempdir;

const CIRCLE: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"><circle cx="5" cy="5" r="4" fill="#20c0ff"/></svg>"##;

fn png(width: u32, height: u32) -> Vec<u8> {
    let picture = image::RgbImage::from_pixel(width, height, image::Rgb([200, 30, 90]));
    let mut bytes = std::io::Cursor::new(Vec::new());
    picture
        .write_to(&mut bytes, image::ImageFormat::Png)
        .unwrap();
    bytes.into_inner()
}

/// A `.ico` with `picture` inside.
fn ico(picture: &[u8]) -> Vec<u8> {
    let mut bytes = vec![0, 0, 1, 0, 1, 0, 32, 32, 0, 0, 1, 0, 32, 0];
    bytes.extend((picture.len() as u32).to_le_bytes());
    bytes.extend(22_u32.to_le_bytes());
    bytes.extend(picture);
    bytes
}

/// Whether a folder with only this file has an icon.
fn has(path: &str, content: &[u8]) -> bool {
    let dir = tempdir().unwrap();
    let file = dir.path().join(path);
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(file, content).unwrap();
    find(dir.path()).is_some()
}

#[test]
fn the_icon_is_looked_for_in_the_usual_places() {
    for path in [
        "favicon.svg",
        "logo.svg",
        "public/favicon.svg",
        "static/icon.svg",
        "app/icon.svg",
        "src/app/apple-touch-icon.svg",
        "assets/logo.svg",
        "src-tauri/icons/icon.svg",
        ".github/app-icon.svg",
    ] {
        assert!(has(path, CIRCLE.as_bytes()), "{path}");
    }
    assert!(!has("src/icon.svg", CIRCLE.as_bytes()));
    assert!(!has("other.svg", CIRCLE.as_bytes()));
    assert!(has("icon.png", &png(32, 32)));
    assert!(has("favicon.ico", &ico(&png(32, 32))));
    assert!(!has("package.json", b"{}"));
}

#[test]
fn what_is_broken_too_big_or_no_icon_is_left_out() {
    assert!(!has("icon.png", b"not a picture"));
    assert!(!has("icon.svg", b"<svg"));
    // It draws nothing.
    assert!(!has(
        "icon.svg",
        br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 9 9"/>"#
    ));
    // Only the bitmaps the app does not read, and one that says to be longer than it is.
    assert!(!has("favicon.ico", &ico(&[40, 0, 0, 0])));
    assert!(!has("favicon.ico", &ico(&png(32, 32))[..60]));
    assert!(!has("favicon.ico", &[0, 0, 1, 0]));
    assert!(!has("icon.png", &png(4096, 4096)), "its side");
    let mut heavy = png(32, 32);
    heavy.resize(3 * 1024 * 1024, 0);
    assert!(!has("icon.png", &heavy), "its bytes");
    assert!(!has("logo.png", &png(200, 40)), "a wordmark");
    let uses = "<use href=\"#a\"/>".repeat(40);
    let endless = CIRCLE.replace("<circle", &format!("{uses}<circle"));
    assert!(!has("icon.svg", endless.as_bytes()));

    // The next one is as good.
    let dir = tempdir().unwrap();
    fs::write(dir.path().join("favicon.png"), "broken").unwrap();
    fs::write(dir.path().join("logo.svg"), CIRCLE).unwrap();
    assert!(find(dir.path()).is_some());
}

#[cfg(unix)]
#[test]
fn nothing_out_of_the_repository_is_read() {
    let dir = tempdir().unwrap();
    let outside = dir.path().join("outside.svg");
    fs::write(&outside, CIRCLE).unwrap();
    fs::write(dir.path().join("outside.png"), png(32, 32)).unwrap();
    let root = dir.path().join("api");
    fs::create_dir_all(root.join("art")).unwrap();
    std::os::unix::fs::symlink(&outside, root.join("icon.svg")).unwrap();
    std::os::unix::fs::symlink(dir.path(), root.join("public")).unwrap();
    assert!(find(&root).is_none());
    // Nor by what a drawing asks for.
    let picture = dir.path().join("outside.png");
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 9 9"><image href="{}" width="9" height="9"/></svg>"#,
        picture.display()
    );
    fs::write(root.join("logo.svg"), svg).unwrap();
    assert!(find(&root).is_none());
    // A link inside is fine.
    fs::write(root.join("art/a.svg"), CIRCLE).unwrap();
    std::os::unix::fs::symlink("art/a.svg", root.join("app-icon.svg")).unwrap();
    assert!(find(&root).is_some());
}

#[test]
fn an_icon_that_does_not_fill_a_circle_says_how_light_it_is() {
    let light = |shape: &str| {
        let dir = tempdir().unwrap();
        let svg = CIRCLE.split_inclusive('>').next().unwrap().to_owned() + shape + "</svg>";
        fs::write(dir.path().join("icon.svg"), svg).unwrap();
        find(dir.path()).unwrap().light
    };
    assert!(light(r#"<path d="M5 1 9 9H1z" fill="currentColor"/>"#).unwrap() < 0.05);
    assert!(light(r#"<path d="M5 1 9 9H1z" fill="white"/>"#).unwrap() > 0.95);
    // The margins and the round corners of an app's icon are not a part of it.
    assert_eq!(
        light(r#"<rect x="1" y="1" width="8" height="8" rx="2"/>"#),
        None
    );
    assert_eq!(light(r#"<circle cx="5" cy="5" r="4"/>"#), None);
    let dir = tempdir().unwrap();
    fs::write(dir.path().join("icon.png"), png(32, 32)).unwrap();
    assert_eq!(find(dir.path()).unwrap().light, None);
}

#[test]
fn the_letter_is_the_first_letter_or_digit() {
    for (name, expected) in [
        ("api", "A"),
        (".dotfiles", "D"),
        ("42-things", "4"),
        ("ñandú", "Ñ"),
        ("--", "#"),
    ] {
        assert_eq!(letter(name), expected, "{name}");
    }
}

fn luminance(color: Color) -> f32 {
    let [red, green, blue, _] = color.into_linear();
    0.2126 * red + 0.7152 * green + 0.0722 * blue
}

fn contrast(a: Color, b: Color) -> f32 {
    let (a, b) = (luminance(a) + 0.05, luminance(b) + 0.05);
    a.max(b) / a.min(b)
}

fn hue_of(color: Color) -> f32 {
    let Color { r, g, b, .. } = color;
    let (high, low) = (r.max(g).max(b), r.min(g).min(b));
    let sixth = if high == r {
        (g - b) / (high - low)
    } else if high == g {
        2.0 + (b - r) / (high - low)
    } else {
        4.0 + (r - g) / (high - low)
    };
    (sixth * 60.0).rem_euclid(360.0)
}

#[test]
fn the_color_of_a_project_is_stable_readable_and_no_state() {
    // Written down: another one after an update would be a change to see.
    let mut hues: Vec<f32> = (0..200).map(|id| hue(&format!("project-{id}"))).collect();
    assert_eq!(hues[..4], [308.0, 187.0, 330.0, 308.0]);
    hues.sort_by(f32::total_cmp);
    hues.dedup();
    assert_eq!(hues.len(), 8);
    let states = |p: &Palette| [p.approval, p.question, p.working, p.done, p.failed].map(hue_of);
    for hue in hues {
        for (mode, palette) in [(Mode::Dark, &DARK), (Mode::Light, &LIGHT)] {
            let (tile, letter) = colors(hue, mode);
            assert!(
                contrast(tile, letter) >= 4.5,
                "{hue} {mode:?}: {}",
                contrast(tile, letter)
            );
            assert!((hue_of(tile) - hue).abs() < 1.0 && (hue_of(letter) - hue).abs() < 1.0);
            for state in states(palette) {
                let apart = (hue - state).abs();
                let apart = apart.min(360.0 - apart);
                assert!(apart >= 20.0, "{hue} {state}");
            }
        }
    }
}

fn repository(path: &Path) {
    fs::create_dir_all(path).unwrap();
    for args in [
        &["init", "-q"][..],
        &["commit", "-q", "--allow-empty", "-m", "x"],
    ] {
        let mut git = Command::new("git");
        git.args(["-c", "user.name=T", "-c", "user.email=t@example.com"]);
        assert!(git.args(args).current_dir(path).status().unwrap().success());
    }
}

fn icon_of(app: &App, name: &str) -> bool {
    let mut projects = app.sidebar().projects.iter();
    let entry = projects.find(|entry| entry.project.name == name).unwrap();
    app.project_icon(&entry.project.id).is_some()
}

#[tokio::test]
async fn the_icons_are_read_once_and_again_when_a_folder_is_back() {
    fake();
    let dir = tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let data = root.join("data");
    let core = Core::initialize(data.clone()).unwrap();
    let mut ids = Vec::new();
    for name in ["api", "web"] {
        repository(&root.join(name));
        match core.add_project(root.join(name)).await.unwrap() {
            ProjectFolder::Added(project) => ids.push(project.id),
            existing => panic!("{existing:?}"),
        }
    }
    drop(core);
    fs::write(root.join("api/icon.svg"), CIRCLE).unwrap();
    let mut app = boot(data).await;
    assert!(icon_of(&app, "api"));
    assert!(!icon_of(&app, "web"));
    // Not at each look.
    fs::write(root.join("web/icon.svg"), CIRCLE).unwrap();
    let missing = |gone: &[&String]| {
        let gone = gone.iter().map(|id| (*id).clone()).collect();
        talo_app::Message::Projects(projects::Event::Missing(gone))
    };
    send(&mut app, missing(&[])).await;
    assert!(!icon_of(&app, "web"));
    send(&mut app, missing(&[&ids[0], &ids[1]])).await;
    assert!(!icon_of(&app, "api"), "a folder that is gone has no icon");
    send(&mut app, missing(&[])).await;
    assert!(icon_of(&app, "api") && icon_of(&app, "web"));

    // Only the project without one has a letter, and the threads without a project none.
    fs::remove_file(root.join("web/icon.svg")).unwrap();
    let app = boot(root.join("data")).await;
    let mut window = Window::open(app, Size::new(1100.0, 700.0)).await;
    assert_eq!(window.count("W"), 1);
    assert_eq!(window.count("A"), 0);
}
