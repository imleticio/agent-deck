//! The app's visual tokens (HU #26): a flat black palette and a light one, their state colors and
//! the radii, as an iced custom [`Theme`]. `border`, `input` and `sidebar_border` are translucent
//! in dark; [`crate::styles::over`] composites them in sRGB over what they sit on.

use std::ffi::OsStr;

use iced::{Color, Theme};

/// The tokens of one palette.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Palette {
    pub background: Color,
    pub foreground: Color,
    /// Surfaces: cards, menus, the message field.
    pub card: Color,
    /// The app's accent: the main button and what is chosen. Without a hue, as the background may be
    /// any picture.
    pub primary: Color,
    pub primary_foreground: Color,
    pub secondary: Color,
    pub muted: Color,
    pub muted_foreground: Color,
    /// Hovered and chosen options.
    pub accent: Color,
    pub destructive: Color,
    pub border: Color,
    pub input: Color,
    /// Focus and selected text.
    pub ring: Color,
    pub link: Color,
    pub sidebar: Color,
    pub sidebar_foreground: Color,
    pub sidebar_accent: Color,
    pub sidebar_border: Color,
    /// An agent waits for my permission.
    pub approval: Color,
    /// An agent asks me something.
    pub question: Color,
    pub working: Color,
    pub done: Color,
    pub failed: Color,
}

/// Claude's own color, for its mark, in both palettes.
pub const CLAUDE: Color = Color::from_rgb8(0xd9, 0x77, 0x57);

pub const LIGHT: Palette = Palette {
    background: Color::from_rgb8(0xfc, 0xfc, 0xfc),
    foreground: Color::from_rgb8(0x18, 0x18, 0x1b),
    card: Color::WHITE,
    primary: Color::from_rgb8(0x18, 0x18, 0x1b),
    primary_foreground: Color::WHITE,
    secondary: Color::from_rgb8(0xf0, 0xf0, 0xf2),
    muted: Color::from_rgb8(0xf0, 0xf0, 0xf2),
    muted_foreground: Color::from_rgb8(0x71, 0x71, 0x7b),
    accent: Color::from_rgb8(0xf0, 0xf0, 0xf2),
    destructive: Color::from_rgb8(0xc1, 0x00, 0x07),
    border: Color::from_rgb8(0xe4, 0xe4, 0xe7),
    input: Color::from_rgb8(0xe4, 0xe4, 0xe7),
    ring: Color::from_rgb8(0x71, 0x71, 0x7b),
    link: Color::from_rgb8(0x14, 0x47, 0xe6),
    sidebar: Color::from_rgb8(0xfa, 0xfa, 0xfa),
    sidebar_foreground: Color::from_rgb8(0x18, 0x18, 0x1b),
    sidebar_accent: Color::from_rgb8(0xee, 0xee, 0xf0),
    sidebar_border: Color::from_rgb8(0xe4, 0xe4, 0xe7),
    approval: Color::from_rgb8(0xbb, 0x4d, 0x00),
    question: Color::from_rgb8(0x43, 0x2d, 0xd7),
    working: Color::from_rgb8(0x14, 0x47, 0xe6),
    done: Color::from_rgb8(0x00, 0x7a, 0x55),
    failed: Color::from_rgb8(0xc1, 0x00, 0x07),
};

pub const DARK: Palette = Palette {
    background: Color::BLACK,
    foreground: Color::from_rgb8(0xf5, 0xf5, 0xf5),
    card: Color::from_rgb8(0x11, 0x11, 0x11),
    primary: Color::from_rgb8(0xf5, 0xf5, 0xf5),
    primary_foreground: Color::BLACK,
    secondary: Color::from_rgb8(0x1c, 0x1c, 0x1c),
    muted: Color::from_rgb8(0x1c, 0x1c, 0x1c),
    muted_foreground: Color::from_rgb8(0xa1, 0xa1, 0xa1),
    accent: Color::from_rgb8(0x1c, 0x1c, 0x1c),
    destructive: Color::from_rgb8(0xff, 0x64, 0x67),
    border: Color::from_rgba8(255, 255, 255, 0.08),
    input: Color::from_rgba8(255, 255, 255, 0.08),
    ring: Color::from_rgb8(0x8a, 0x8a, 0x8a),
    link: Color::from_rgb8(0x51, 0xa2, 0xff),
    sidebar: Color::BLACK,
    sidebar_foreground: Color::from_rgb8(0xf5, 0xf5, 0xf5),
    sidebar_accent: Color::from_rgb8(0x1a, 0x1a, 0x1a),
    sidebar_border: Color::from_rgba8(255, 255, 255, 0.08),
    approval: Color::from_rgb8(0xff, 0xb9, 0x00),
    question: Color::from_rgb8(0x7c, 0x86, 0xff),
    working: Color::from_rgb8(0x51, 0xa2, 0xff),
    done: Color::from_rgb8(0x00, 0xd4, 0x92),
    failed: Color::from_rgb8(0xff, 0x64, 0x67),
};

/// Buttons, rows and fields.
pub const RADIUS: f32 = 8.0;
/// Small marks: tags, inline code.
pub const RADIUS_SM: f32 = 4.0;
pub const RADIUS_MD: f32 = 6.0;
/// Cards and bubbles.
pub const RADIUS_XL: f32 = 12.0;
/// The message field.
pub const RADIUS_2XL: f32 = 16.0;

/// Light or dark palette. Dark by default, whatever macOS's appearance.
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

    /// The iced theme for this palette.
    pub fn theme(self) -> Theme {
        let name = match self {
            Mode::Light => "agent-deck Light",
            Mode::Dark => "agent-deck Dark",
        };
        let palette = self.palette();
        Theme::custom(
            name,
            iced::theme::Palette {
                background: palette.background,
                text: palette.foreground,
                primary: palette.primary,
                danger: palette.destructive,
                success: palette.done,
                warning: palette.approval,
            },
        )
    }
}

/// The mode for the value of `AGENT_DECK_THEME`: unset → dark, `light`, `dark`; anything else → dark
/// plus the warning to print on stderr, `Unknown theme: <value>. Use light or dark`.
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
                "Unknown theme: {}. Use light or dark",
                value.to_string_lossy()
            )),
        ),
    }
}
