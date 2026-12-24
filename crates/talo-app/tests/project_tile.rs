//! The circle of a project (HU #7): its repository's icon, or its letter and its color.

mod common;

use std::fs;
use std::path::Path;
use std::process::Command;

use common::claude::{fake, send};
use common::{boot, window::Window};
use iced::{Color, Size};
use talo_app::project_tile::{colors, find, hue, hues, letter};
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

fn drawing(inside: &str) -> String {
    format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:s="http://www.w3.org/2000/svg" xmlns:x="http://www.w3.org/1999/xlink" viewBox="0 0 10 10">{inside}<path d="M1 1h8v8H1z"/></svg>"##
    )
}

/// Whether a drawing with this in it is taken, which is said soon.
fn draws(inside: &str) -> bool {
    let start = std::time::Instant::now();
    let drawn = has("icon.svg", drawing(inside).as_bytes());
    let took = start.elapsed();
    assert!(took < std::time::Duration::from_secs(5), "{took:?}");
    drawn
}

#[test]
fn a_drawing_within_a_drawing_without_end_is_left_out() {
    assert!(draws(""));
    let nested = |levels: usize| "<g>".repeat(levels) + &"</g>".repeat(levels);
    assert!(draws(&nested(10)));
    assert!(!draws(&nested(100)));
    assert!(!draws(&nested(3000)), "it would end the app");
    assert!(!draws(&"<g>".repeat(20_000)), "not even closed");
}

#[test]
fn patterns_in_patterns_are_left_out() {
    let mut patterns = String::new();
    for level in 0..10 {
        let inside = format!(
            r##"<rect width="9" height="9" fill="url(#p{})"/>"##,
            level + 1
        );
        patterns += &format!(
            r#"<pattern id="p{level}" width=".1" height=".1">{}</pattern>"#,
            inside.repeat(10)
        );
    }
    assert!(!draws(&format!(
        r##"{patterns}<rect width="9" height="9" fill="url(#p0)"/>"##
    )));
}

#[test]
fn what_multiplies_loads_or_hides_is_left_out() {
    for inside in [
        r##"<g id="a"><path d="M1 1h1v1z"/></g><s:use href="#a"/>"##,
        r##"<g id="a"><path d="M1 1h1v1z"/></g><use x:href="#a"/>"##,
        r#"<s:pattern id="a"/>"#,
        r#"<mask id="a"/>"#,
        r#"<filter id="a"/>"#,
        r#"<marker id="a"/>"#,
        r#"<image width="9" height="9"/>"#,
        "<foreignObject/>",
        "<svg/>",
        "<text>a</text>",
        r##"<linearGradient id="b" x:href="a.svg#a"/>"##,
        r##"<path x:href="#a"/>"##,
        r##"<path d="M1 1h8" mask="url(#a)"/>"##,
        r##"<path d="M1 1h8" style="filter:url(#a)"/>"##,
        r##"<path d="M1 1h8" style="&#109;ask:url(#a)"/>"##,
        r##"<style>path{marker-end:url(#a)}</style>"##,
        r##"<style><![CDATA[path{MASK:url(#a)}]]></style>"##,
        r##"<style>path{clip-path:url(#a)}</style>"##,
        r##"<style>@import url(a.css);</style>"##,
        // A million dashes.
        r#"<path d="M0 0h9" stroke="red" stroke-dasharray=".00001"/>"#,
        // Clips of clips.
        r##"<clipPath id="a"><path clip-path="url(#b)" d="M1 1h1v1z"/></clipPath>"##,
    ] {
        assert!(!draws(inside), "{inside}");
    }
    assert!(!draws(&r##"<g clip-path="url(#a)"/>"##.repeat(100)));
    assert!(!draws(&"<path/>".repeat(2000)));
    let entities =
        r#"<!DOCTYPE svg [<!ENTITY a "aaaaaaaaaa"><!ENTITY b "&a;&a;&a;&a;&a;&a;&a;&a;">]>"#;
    let svg = format!("{entities}{}", drawing("<desc>&b;</desc>"));
    assert!(!has("icon.svg", svg.as_bytes()));
}

#[test]
fn what_is_much_larger_than_the_drawing_is_left_out() {
    let circle = r#"<circle cx="1" r="1" stroke="red"/>"#;
    for inside in [
        r#"<circle r="1e38"/>"#.to_owned(),
        r#"<path d="M0 0L9-1000000"/>"#.into(),
        r#"<path d="M0 0L.5.5e30"/>"#.into(),
        r#"<path d="M0 0L9 9" style="stroke-width:1e30"/>"#.into(),
        format!(r#"<g transform="scale(1e30)">{circle}</g>"#),
        // It would take a minute, and each number of it is small.
        format!(
            r#"{0}{circle}{1}"#,
            r#"<g transform="scale(100)">"#.repeat(4),
            "</g>".repeat(4)
        ),
    ] {
        assert!(!draws(&inside), "{inside}");
    }
    // As potrace writes them, and with the names and colors that are like numbers.
    let potrace = r##"<g transform="translate(0,10) scale(0.001,-0.001)" fill="#99999999"><path id="p1e99" class="c1e99" d="M5120 5e3l-20 1e-9 10.5.5z"/></g>"##;
    assert!(draws(potrace));
}

#[test]
fn what_is_said_in_pieces_or_with_a_prefix_is_left_out() {
    // usvg joins the pieces; the dashes would take minutes.
    let line = r#"<path d="M0 0h9" stroke="red"/>"#;
    for style in [
        "path{stroke-dash<![CDATA[array]]>:9}",
        "path{stroke-dash<![CDATA[]]>array:9}",
        "<![CDATA[path{stroke-dash]]>array:9}",
        "<![CDATA[path{stroke-dash]]><![CDATA[array:9}]]>",
        "path{stroke-dash<!-- -->array:9}",
        "path{stroke-dash<?a?>array:9}",
        "path{stroke-width:9<![CDATA[9999999]]>}",
    ] {
        assert!(!draws(&format!("<style>{style}</style>{line}")), "{style}");
    }
    for attribute in [
        r#"data-s:stroke-width="99999999""#,
        r#"xmlnss:stroke-width="99999999""#,
        r#"data-s:stroke-dasharray="9""#,
        r##"data-s:mask="url(#a)""##,
    ] {
        let prefixes = r#"xmlns:data-s="http://www.w3.org/2000/svg" xmlns:xmlnss="http://www.w3.org/2000/svg""#;
        let inside = format!(r#"<g {prefixes}><path d="M0 0h9" stroke="red" {attribute}/></g>"#);
        assert!(!draws(&inside), "{attribute}");
        // Where the size of what is drawn does not tell.
        let inside =
            format!(r#"<clipPath id="a" {prefixes}><path d="M0 0h9" {attribute}/></clipPath>"#);
        assert!(!draws(&inside), "{attribute} in a clip");
    }
    // What says nothing of the drawing.
    let named =
        r#"<g data-id="99999999" xmlns:a="http://a.com/99999999"><path d="M1 1h1v1z"/></g>"#;
    assert!(draws(named));
}

#[test]
fn an_ordinary_logo_is_drawn() {
    for inside in [
        // As design tools write them.
        r##"<g clip-path="url(#clip0)"><rect width="9" height="9" rx="2" fill="url(#paint0)"/></g>
            <defs><linearGradient id="paint0" x1="0" y1="0" x2="9" y2="9" gradientUnits="userSpaceOnUse">
            <stop stop-color="#f0f"/><stop offset="1" stop-color="#00f"/></linearGradient>
            <clipPath id="clip0"><rect width="9" height="9" fill="white"/></clipPath></defs>"##,
        r#"<title>Logo &amp; name</title><!-- <use/> --><defs><style>.cls-1{fill:#1b2a49;}</style></defs>
            <g id="Layer_1" data-name="Layer 1"><path class="cls-1" d="M1,1L9,9z"/></g>"#,
        r#"<style type="text/css"><![CDATA[ .st0{fill:url(#a);} ]]></style><radialGradient id='a'><stop offset="0"/></radialGradient><circle class="st0" cx="5" cy="5" r="4"/>"#,
        r#"<g fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" transform="rotate(4 5 5)"><polyline points="1 1 5 5"/><line x1="1" x2="3"/><polygon points="1 1 5 5 1 5"/><ellipse rx="2" ry="1" style="opacity:.5"/></g>"#,
    ] {
        assert!(draws(inside), "{inside}");
    }
    // A gradient with the stops of another one, and of so many as fit; and without end.
    let linked = |gradients: usize, last: usize| -> String {
        let next = |it: usize| if it + 1 < gradients { it + 1 } else { last };
        let link = |it| format!(r##"<linearGradient id="a{it}" x:href="#a{}"/>"##, next(it));
        (0..gradients).map(link).collect::<String>()
            + r##"<rect width="9" height="9" fill="url(#a0)"/>"##
    };
    for (gradients, last) in [(2, 9), (500, 999), (500, 0), (1, 0)] {
        assert!(draws(&linked(gradients, last)), "{gradients} {last}");
    }
    let head = r#"<?xml version="1.0" encoding="UTF-8"?>"#;
    let svg = format!("\u{feff}{head}\n<!-- a > b -->\n{}", drawing(""));
    assert!(has("icon.svg", svg.as_bytes()));
}

#[test]
fn the_most_that_a_drawing_can_ask_for_is_little() {
    // Wide lines that cross all the others, in as much as fits.
    let lines: String = (0..15_000).map(|line| ["0 9 ", "9 0 "][line % 2]).collect();
    let path = format!(
        r#"<path fill="none" stroke="red" stroke-linejoin="round" stroke-width=".5" d="M0 0 {lines}"/>"#
    );
    assert!(draws(&path), "it is as large as it can be");
    let clip = path.replace("fill=\"none\"", "");
    let clipped = r##"<g clip-path="url(#a)"><path d="M0 0h9v9z"/></g>"##.repeat(4);
    assert!(draws(&format!(
        r#"<clipPath id="a">{clip}</clipPath>{clipped}"#
    )));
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

#[test]
fn projects_share_a_color_only_when_there_are_more_than_colors() {
    let ids: Vec<String> = (0..20).map(|id| format!("project-{id}")).collect();
    let all = hues(ids.iter().map(String::as_str));
    for eight in all.chunks(8) {
        let mut different = eight.to_vec();
        different.sort_by(f32::total_cmp);
        different.dedup();
        assert_eq!(different.len(), eight.len(), "{all:?}");
    }
    // One more does not change the ones before, and the first has the color it always had.
    for count in 0..ids.len() {
        assert_eq!(hues(ids[..count].iter().map(String::as_str)), all[..count]);
    }
    assert_eq!(all[0], hue(&ids[0]));
    // The first ones are not even alike.
    for start in 0..200 {
        let ids: Vec<String> = (0..4).map(|id| format!("{start}-{id}")).collect();
        let four = hues(ids.iter().map(String::as_str));
        for (index, a) in four.iter().enumerate() {
            for b in &four[..index] {
                let apart = (a - b).abs();
                assert!(apart.min(360.0 - apart) >= 40.0, "{four:?}");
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
