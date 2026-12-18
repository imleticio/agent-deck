//! HU #15 CA1 and CA2: Talo's tokens converted from OKLCH to sRGB, the radii, and `TALO_THEME`.

use std::ffi::OsStr;

use iced::Color;
use talo_app::theme::{self, Mode, Palette};

/// ±1/255 per channel (CA1).
const TOLERANCE: f32 = 1.0 / 255.0 + 1e-6;

fn assert_close(name: &str, actual: Color, expected: [f32; 4]) {
    let actual = [actual.r, actual.g, actual.b, actual.a];
    for (channel, (a, e)) in actual.iter().zip(expected).enumerate() {
        assert!(
            (a - e).abs() <= TOLERANCE,
            "{name} channel {channel}: {a} (×255 = {}) vs expected {e} (×255 = {})",
            a * 255.0,
            e * 255.0,
        );
    }
}

fn rgba8(r: f32, g: f32, b: f32, a: f32) -> [f32; 4] {
    [r / 255.0, g / 255.0, b / 255.0, a]
}

/// Expected sRGB values computed independently with the CSS Color 4 reference path
/// (OKLab → LMS → XYZ D65 → linear sRGB → sRGB gamma, clipped), written here as numbers.
#[test]
fn s1_background_foreground_sidebar_and_border_match_srgb_in_both_palettes() {
    // :root
    assert_close(
        "light background",
        theme::LIGHT.background,
        rgba8(255.0, 255.0, 255.0, 1.0),
    );
    assert_close(
        "light foreground",
        theme::LIGHT.foreground,
        rgba8(10.04, 10.04, 10.04, 1.0),
    );
    assert_close(
        "light sidebar",
        theme::LIGHT.sidebar,
        rgba8(249.97, 249.97, 249.97, 1.0),
    );
    assert_close(
        "light border",
        theme::LIGHT.border,
        rgba8(229.03, 229.03, 229.03, 1.0),
    );
    // .dark
    assert_close(
        "dark background",
        theme::DARK.background,
        rgba8(9.93, 12.41, 15.61, 1.0),
    );
    assert_close(
        "dark foreground",
        theme::DARK.foreground,
        rgba8(232.45, 235.35, 239.15, 1.0),
    );
    assert_close(
        "dark sidebar",
        theme::DARK.sidebar,
        rgba8(6.00, 7.40, 9.48, 1.0),
    );
    // oklch(1 0 0 / 9%)
    assert_close(
        "dark border",
        theme::DARK.border,
        rgba8(255.0, 255.0, 255.0, 0.09),
    );
}

/// OKLCH → sRGB with Björn Ottosson's direct OKLab → linear sRGB matrices
/// (<https://bottosson.github.io/posts/oklab/>), a different path from the expected numbers above.
fn oklch(l: f32, c: f32, h: f32, alpha: f32) -> [f32; 4] {
    let (l, c, h) = (f64::from(l), f64::from(c), f64::from(h).to_radians());
    let (a, b) = (c * h.cos(), c * h.sin());
    let l_ = (l + 0.396_337_777_4 * a + 0.215_803_757_3 * b).powi(3);
    let m_ = (l - 0.105_561_345_8 * a - 0.063_854_172_8 * b).powi(3);
    let s_ = (l - 0.089_484_177_5 * a - 1.291_485_548_0 * b).powi(3);
    let linear = [
        4.076_741_662_1 * l_ - 3.307_711_591_3 * m_ + 0.230_969_929_2 * s_,
        -1.268_438_004_6 * l_ + 2.609_757_401_1 * m_ - 0.341_319_396_5 * s_,
        -0.004_196_086_3 * l_ - 0.703_418_614_7 * m_ + 1.707_614_701_0 * s_,
    ];
    let gamma = |x: f64| {
        let x = x.clamp(0.0, 1.0);
        if x <= 0.003_130_8 {
            12.92 * x
        } else {
            1.055 * x.powf(1.0 / 2.4) - 0.055
        }
    };
    [
        gamma(linear[0]) as f32,
        gamma(linear[1]) as f32,
        gamma(linear[2]) as f32,
        alpha,
    ]
}

/// Every CA1 token of `src/index.css` (Talo `ab2ebb1`), with its OKLCH source.
fn tokens(palette: &Palette, dark: bool) -> Vec<(&'static str, Color, [f32; 4])> {
    let p = palette;
    if dark {
        vec![
            ("background", p.background, oklch(0.155, 0.008, 255.0, 1.0)),
            ("foreground", p.foreground, oklch(0.94, 0.006, 255.0, 1.0)),
            ("card", p.card, oklch(0.21, 0.009, 255.0, 1.0)),
            ("primary", p.primary, oklch(0.92, 0.006, 255.0, 1.0)),
            (
                "primary-foreground",
                p.primary_foreground,
                oklch(0.17, 0.008, 255.0, 1.0),
            ),
            ("secondary", p.secondary, oklch(0.26, 0.009, 255.0, 1.0)),
            ("muted", p.muted, oklch(0.245, 0.009, 255.0, 1.0)),
            (
                "muted-foreground",
                p.muted_foreground,
                oklch(0.72, 0.008, 255.0, 1.0),
            ),
            ("accent", p.accent, oklch(0.26, 0.009, 255.0, 1.0)),
            (
                "destructive",
                p.destructive,
                oklch(0.704, 0.191, 22.216, 1.0),
            ),
            ("border", p.border, oklch(1.0, 0.0, 0.0, 0.09)),
            ("input", p.input, oklch(1.0, 0.0, 0.0, 0.13)),
            ("ring", p.ring, oklch(0.72, 0.008, 255.0, 1.0)),
            ("sidebar", p.sidebar, oklch(0.13, 0.006, 255.0, 1.0)),
            (
                "sidebar-foreground",
                p.sidebar_foreground,
                oklch(0.94, 0.006, 255.0, 1.0),
            ),
            (
                "sidebar-accent",
                p.sidebar_accent,
                oklch(0.23, 0.009, 255.0, 1.0),
            ),
            (
                "sidebar-border",
                p.sidebar_border,
                oklch(1.0, 0.0, 0.0, 0.08),
            ),
        ]
    } else {
        vec![
            ("background", p.background, oklch(1.0, 0.0, 0.0, 1.0)),
            ("foreground", p.foreground, oklch(0.145, 0.0, 0.0, 1.0)),
            ("card", p.card, oklch(1.0, 0.0, 0.0, 1.0)),
            ("primary", p.primary, oklch(0.205, 0.0, 0.0, 1.0)),
            (
                "primary-foreground",
                p.primary_foreground,
                oklch(0.985, 0.0, 0.0, 1.0),
            ),
            ("secondary", p.secondary, oklch(0.97, 0.0, 0.0, 1.0)),
            ("muted", p.muted, oklch(0.97, 0.0, 0.0, 1.0)),
            (
                "muted-foreground",
                p.muted_foreground,
                oklch(0.556, 0.0, 0.0, 1.0),
            ),
            ("accent", p.accent, oklch(0.97, 0.0, 0.0, 1.0)),
            (
                "destructive",
                p.destructive,
                oklch(0.577, 0.245, 27.325, 1.0),
            ),
            ("border", p.border, oklch(0.922, 0.0, 0.0, 1.0)),
            ("input", p.input, oklch(0.922, 0.0, 0.0, 1.0)),
            ("ring", p.ring, oklch(0.708, 0.0, 0.0, 1.0)),
            ("sidebar", p.sidebar, oklch(0.985, 0.0, 0.0, 1.0)),
            (
                "sidebar-foreground",
                p.sidebar_foreground,
                oklch(0.145, 0.0, 0.0, 1.0),
            ),
            (
                "sidebar-accent",
                p.sidebar_accent,
                oklch(0.97, 0.0, 0.0, 1.0),
            ),
            (
                "sidebar-border",
                p.sidebar_border,
                oklch(0.922, 0.0, 0.0, 1.0),
            ),
        ]
    }
}

#[test]
fn s1_every_token_is_its_oklch_source_converted_to_srgb() {
    for (palette, dark, name) in [
        (&theme::LIGHT, false, "light"),
        (&theme::DARK, true, "dark"),
    ] {
        for (token, actual, expected) in tokens(palette, dark) {
            assert_close(&format!("{name} {token}"), actual, expected);
        }
    }
}

#[test]
fn s1_radius_is_10_px_with_its_variants() {
    assert_eq!(theme::RADIUS, 10.0);
    assert_eq!(theme::RADIUS_SM, 6.0);
    assert_eq!(theme::RADIUS_MD, 8.0);
    assert_eq!(theme::RADIUS_XL, 14.0);
    assert_eq!(theme::RADIUS_2XL, 18.0);
}

#[test]
fn s2_without_talo_theme_the_palette_is_dark() {
    assert_eq!(theme::mode_from_env(None), (Mode::Dark, None));
}

#[test]
fn s2_talo_theme_light_and_dark_select_the_palette() {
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
fn s2_an_invalid_talo_theme_warns_and_falls_back_to_dark() {
    assert_eq!(
        theme::mode_from_env(Some(OsStr::new("sepia"))),
        (
            Mode::Dark,
            Some("Tema desconocido: sepia. Usá light o dark".to_string())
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
