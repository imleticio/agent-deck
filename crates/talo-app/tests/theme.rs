//! HU #26 CA1 and CA2: the flat palettes, the state colors and the radii; HU #15 CA2: `AGENT_DECK_THEME`.

mod common;

use std::ffi::OsStr;

use iced::Color;
use iced::widget::button;
use talo_app::theme::{self, Mode, Palette};
use talo_app::{Message, styles};

fn hex(rgb: u32) -> Color {
    Color::from_rgb8((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8)
}

#[test]
fn h26_ca1_the_dark_palette_is_flat_black() {
    let p = &theme::DARK;
    assert_eq!(p.background, hex(0x000000));
    assert_eq!(p.sidebar, hex(0x000000));
    assert_eq!(p.card, hex(0x111111));
    assert_eq!(p.foreground, hex(0xf5f5f5));
    assert_eq!(p.sidebar_foreground, hex(0xf5f5f5));
    assert_eq!(p.muted_foreground, hex(0xa1a1a1));
    assert_eq!(p.border, Color::from_rgba8(255, 255, 255, 0.08));
    assert_eq!(p.sidebar_border, p.border);
}

#[test]
fn h26_ca1_the_light_palette() {
    let p = &theme::LIGHT;
    assert_eq!(p.background, hex(0xfcfcfc));
    assert_eq!(p.sidebar, hex(0xfafafa));
    assert_eq!(p.card, hex(0xffffff));
    assert_eq!(p.foreground, hex(0x18181b));
    assert_eq!(p.sidebar_foreground, hex(0x18181b));
    assert_eq!(p.muted_foreground, hex(0x71717b));
    assert_eq!(p.border, hex(0xe4e4e7));
    assert_eq!(p.sidebar_border, p.border);
}

/// WCAG contrast of two opaque colors.
fn contrast(a: Color, b: Color) -> f32 {
    let luminance = |c: Color| c.relative_luminance();
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// The background may be any picture: only a color without a hue goes with all of them.
#[test]
fn s15_the_accent_has_no_hue_and_reads_well() {
    let spread = |c: Color| c.r.max(c.g).max(c.b) - c.r.min(c.g).min(c.b);
    for p in [&theme::DARK, &theme::LIGHT] {
        assert!(spread(p.primary) < 0.05 && spread(p.ring) < 0.05);
        // The focus is seen.
        assert!(contrast(p.ring, p.background) >= 3.0);
        assert!(contrast(p.link, p.background) >= 4.5);
        let fill = |status| {
            let style = styles::primary(p)(&iced::Theme::Dark, status);
            assert_eq!(style.text_color, p.primary_foreground);
            let Some(iced::Background::Color(fill)) = style.background else {
                panic!("a solid fill");
            };
            assert!(contrast(fill, style.text_color) >= 4.5);
            fill
        };
        assert_eq!(fill(button::Status::Active), p.primary);
        assert_ne!(fill(button::Status::Hovered), p.primary);
    }
}

#[test]
fn h26_ca2_the_state_colors_of_both_palettes() {
    let states = |p: &Palette| [p.approval, p.question, p.working, p.done, p.failed];
    assert_eq!(
        states(&theme::DARK),
        [0xffb900, 0x7c86ff, 0x51a2ff, 0x00d492, 0xff6467].map(hex)
    );
    assert_eq!(
        states(&theme::LIGHT),
        [0xbb4d00, 0x432dd7, 0x1447e6, 0x007a55, 0xc10007].map(hex)
    );
}

#[tokio::test]
async fn h26_ca2_the_agent_dot_uses_the_palette_of_the_theme() {
    let dir = tempfile::tempdir().unwrap();
    for mode in [Mode::Dark, Mode::Light] {
        let p = mode.palette();
        let mut app = common::boot(dir.path().to_path_buf()).await.with_theme(mode);
        assert_eq!(app.agent_dot(), p.muted_foreground, "checking");
        let task = app.update(Message::AgentStatus(None));
        common::run(&mut app, task).await;
        assert_eq!(app.agent_dot(), p.done);
        let task = app.update(Message::AgentStatus(Some("no".into())));
        common::run(&mut app, task).await;
        assert_eq!(app.agent_dot(), p.failed);
    }
}

#[test]
fn h26_the_radii_are_4_6_8_12_and_16() {
    assert_eq!(theme::RADIUS_SM, 4.0);
    assert_eq!(theme::RADIUS_MD, 6.0);
    assert_eq!(theme::RADIUS, 8.0);
    assert_eq!(theme::RADIUS_XL, 12.0);
    assert_eq!(theme::RADIUS_2XL, 16.0);
}

#[test]
fn s2_without_agent_deck_theme_the_palette_is_dark() {
    assert_eq!(theme::mode_from_env(None), (Mode::Dark, None));
}

#[test]
fn s2_agent_deck_theme_light_and_dark_select_the_palette() {
    assert_eq!(
        theme::mode_from_env(Some(OsStr::new("light"))),
        (Mode::Light, None)
    );
    assert_eq!(
        theme::mode_from_env(Some(OsStr::new("dark"))),
        (Mode::Dark, None)
    );
    assert_eq!(Mode::Light.palette(), &theme::LIGHT);
    assert_eq!(Mode::Dark.palette(), &theme::DARK);
}

#[test]
fn s2_an_invalid_agent_deck_theme_warns_and_falls_back_to_dark() {
    assert_eq!(
        theme::mode_from_env(Some(OsStr::new("sepia"))),
        (
            Mode::Dark,
            Some("Unknown theme: sepia. Use light or dark".to_string())
        )
    );
}

#[test]
fn s2_the_window_uses_the_talo_background_and_foreground() {
    let dir = tempfile::tempdir().unwrap();
    let (app, _) = talo_app::App::without_agent_check(Some(dir.path().to_path_buf()));
    let palette = app.theme().palette();
    assert_eq!(palette.background, theme::DARK.background);
    assert_eq!(palette.text, theme::DARK.foreground);

    let (app, _) = talo_app::App::without_agent_check(Some(dir.path().to_path_buf()));
    let palette = app.with_theme(Mode::Light).theme().palette();
    assert_eq!(palette.background, theme::LIGHT.background);
    assert_eq!(palette.text, theme::LIGHT.foreground);
}
