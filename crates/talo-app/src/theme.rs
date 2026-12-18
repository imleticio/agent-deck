//! Talo's visual tokens (HU #15): the colors of `src/index.css` (Talo commit `ab2ebb1`) for
//! `:root` (light) and `.dark`, and its radii, as an iced custom [`Theme`].
//!
//! The colors are OKLCH in Talo's CSS. They are converted to sRGB once, offline, and written
//! here as 8-bit sRGB constants (rounded, so off by at most 0.5/255), each with its OKLCH source
//! in a comment; alpha tokens such as `oklch(1 0 0 / 9%)` keep their alpha. Conversion: OKLCH →
//! OKLab → linear sRGB → sRGB gamma, clipped to the sRGB gamut (CSS Color 4). `tests/theme.rs`
//! recomputes every token from its OKLCH source and checks it within ±1/255 per channel.

use std::ffi::OsStr;

use iced::{Color, Theme};

/// The tokens of one Talo palette (CSS custom property `--<name>`, `-` written `_`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Palette {
    pub background: Color,
    pub foreground: Color,
    pub card: Color,
    pub primary: Color,
    pub primary_foreground: Color,
    pub secondary: Color,
    pub muted: Color,
    pub muted_foreground: Color,
    pub accent: Color,
    pub destructive: Color,
    pub border: Color,
    pub input: Color,
    pub ring: Color,
    pub sidebar: Color,
    pub sidebar_foreground: Color,
    pub sidebar_accent: Color,
    pub sidebar_border: Color,
}

/// `:root` of Talo's `src/index.css`.
pub const LIGHT: Palette = Palette {
    background: Color::from_rgb8(255, 255, 255), // oklch(1 0 0)
    foreground: Color::from_rgb8(10, 10, 10),    // oklch(0.145 0 0)
    card: Color::from_rgb8(255, 255, 255),       // oklch(1 0 0)
    primary: Color::from_rgb8(23, 23, 23),       // oklch(0.205 0 0)
    primary_foreground: Color::from_rgb8(250, 250, 250), // oklch(0.985 0 0)
    secondary: Color::from_rgb8(245, 245, 245),  // oklch(0.97 0 0)
    muted: Color::from_rgb8(245, 245, 245),      // oklch(0.97 0 0)
    muted_foreground: Color::from_rgb8(115, 115, 115), // oklch(0.556 0 0)
    accent: Color::from_rgb8(245, 245, 245),     // oklch(0.97 0 0)
    destructive: Color::from_rgb8(231, 0, 11),   // oklch(0.577 0.245 27.325), clipped
    border: Color::from_rgb8(229, 229, 229),     // oklch(0.922 0 0)
    input: Color::from_rgb8(229, 229, 229),      // oklch(0.922 0 0)
    ring: Color::from_rgb8(161, 161, 161),       // oklch(0.708 0 0)
    sidebar: Color::from_rgb8(250, 250, 250),    // oklch(0.985 0 0)
    sidebar_foreground: Color::from_rgb8(10, 10, 10), // oklch(0.145 0 0)
    sidebar_accent: Color::from_rgb8(245, 245, 245), // oklch(0.97 0 0)
    sidebar_border: Color::from_rgb8(229, 229, 229), // oklch(0.922 0 0)
};

/// `.dark` of Talo's `src/index.css`.
pub const DARK: Palette = Palette {
    background: Color::from_rgb8(10, 12, 16), // oklch(0.155 0.008 255)
    foreground: Color::from_rgb8(232, 235, 239), // oklch(0.94 0.006 255)
    card: Color::from_rgb8(22, 25, 28),       // oklch(0.21 0.009 255)
    primary: Color::from_rgb8(226, 229, 233), // oklch(0.92 0.006 255)
    primary_foreground: Color::from_rgb8(13, 16, 19), // oklch(0.17 0.008 255)
    secondary: Color::from_rgb8(33, 36, 40),  // oklch(0.26 0.009 255)
    muted: Color::from_rgb8(30, 33, 37),      // oklch(0.245 0.009 255)
    muted_foreground: Color::from_rgb8(161, 165, 170), // oklch(0.72 0.008 255)
    accent: Color::from_rgb8(33, 36, 40),     // oklch(0.26 0.009 255)
    destructive: Color::from_rgb8(255, 100, 103), // oklch(0.704 0.191 22.216), clipped
    border: Color::from_rgba8(255, 255, 255, 0.09), // oklch(1 0 0 / 9%)
    input: Color::from_rgba8(255, 255, 255, 0.13), // oklch(1 0 0 / 13%)
    ring: Color::from_rgb8(161, 165, 170),    // oklch(0.72 0.008 255)
    sidebar: Color::from_rgb8(6, 7, 9),       // oklch(0.13 0.006 255)
    sidebar_foreground: Color::from_rgb8(232, 235, 239), // oklch(0.94 0.006 255)
    sidebar_accent: Color::from_rgb8(26, 29, 33), // oklch(0.23 0.009 255)
    sidebar_border: Color::from_rgba8(255, 255, 255, 0.08), // oklch(1 0 0 / 8%)
};

/// `--radius: 0.625rem` (10 px), Tailwind's `rounded-lg`.
pub const RADIUS: f32 = 10.0;
/// `--radius-sm`: 0.6 × [`RADIUS`].
pub const RADIUS_SM: f32 = RADIUS * 0.6;
/// `--radius-md`: 0.8 × [`RADIUS`].
pub const RADIUS_MD: f32 = RADIUS * 0.8;
/// `--radius-xl`: 1.4 × [`RADIUS`].
pub const RADIUS_XL: f32 = RADIUS * 1.4;
/// `--radius-2xl`: 1.8 × [`RADIUS`] (the central panel and the message field).
pub const RADIUS_2XL: f32 = RADIUS * 1.8;

/// Light or dark palette. Dark by default, as Talo, which does not follow macOS's appearance.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Mode {
    Light,
    #[default]
    Dark,
}

impl Mode {
    pub fn palette(self) -> &'static Palette {
        match self {
            Mode::Light => &LIGHT,
            Mode::Dark => &DARK,
        }
    }

    /// The iced theme for this palette: window background and default text are Talo's
    /// `background` and `foreground`. Success and warning (no CA1 tokens) are iced's.
    pub fn theme(self) -> Theme {
        let (name, base) = match self {
            Mode::Light => ("Talo Light", iced::theme::Palette::LIGHT),
            Mode::Dark => ("Talo Dark", iced::theme::Palette::DARK),
        };
        let palette = self.palette();
        Theme::custom(
            name,
            iced::theme::Palette {
                background: palette.background,
                text: palette.foreground,
                primary: palette.primary,
                danger: palette.destructive,
                ..base
            },
        )
    }
}

/// The mode for the value of `TALO_THEME`: unset → dark, `light`, `dark`; anything else → dark
/// plus the warning to print on stderr, `Tema desconocido: <valor>. Usá light o dark`.
pub fn mode_from_env(value: Option<&OsStr>) -> (Mode, Option<String>) {
    let Some(value) = value else {
        return (Mode::default(), None);
    };
    match value.to_str() {
        Some("light") => (Mode::Light, None),
        Some("dark") => (Mode::Dark, None),
        _ => (
            Mode::default(),
            Some(format!(
                "Tema desconocido: {}. Usá light o dark",
                value.to_string_lossy()
            )),
        ),
    }
}
