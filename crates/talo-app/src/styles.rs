//! Widget styles from Talo's tokens ([`crate::theme`]), so no widget keeps iced's default look.
//!
//! Each function takes the app's [`Palette`] and returns the style closure for one widget kind,
//! after the Tailwind classes of Talo's `app-shell.tsx` and `src/index.css`.

use iced::widget::{button, container, rule, scrollable, text_editor};
use iced::{Background, Border, Color, Shadow, Theme, border};

use crate::theme::{Palette, RADIUS, RADIUS_2XL, RADIUS_XL};

/// `color` with its alpha scaled by `a` (Tailwind's opacity modifier, as in `/75`).
pub fn faded(color: Color, a: f32) -> Color {
    Color {
        a: color.a * a,
        ..color
    }
}

/// Only a text color, for the texts and icons inside (no background).
pub fn tinted(color: Color) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        text_color: Some(color),
        ..container::Style::default()
    }
}

/// The window: `talo-shell`'s `bg-sidebar`, under the sidebar and around the central card.
pub fn shell(p: &'static Palette) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        text_color: Some(p.sidebar_foreground),
        background: Some(p.sidebar.into()),
        ..container::Style::default()
    }
}

/// The central panel: `talo-body`, `rounded-2xl border border-border bg-background`.
pub fn card(p: &'static Palette) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        text_color: Some(p.foreground),
        background: Some(p.background.into()),
        border: border::rounded(RADIUS_2XL).width(1).color(p.border),
        shadow: Shadow {
            color: Color::from_rgba(0.0, 0.0, 0.0, 0.08),
            offset: iced::Vector::new(0.0, 12.0),
            blur_radius: 36.0,
        },
        snap: true,
    }
}

/// An error or notice banner: `destructive` border and background, translucent.
pub fn banner(p: &'static Palette) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        text_color: Some(p.foreground),
        background: Some(faded(p.destructive, 0.1).into()),
        border: border::rounded(RADIUS_XL)
            .width(1)
            .color(faded(p.destructive, 0.3)),
        ..container::Style::default()
    }
}

/// The OpenCode status dot: green when ready, else `muted-foreground` (Talo's `bg-emerald-400`).
pub fn dot(color: Color) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: Some(color.into()),
        border: border::rounded(3),
        ..container::Style::default()
    }
}

/// Tailwind's `emerald-400`, the ready dot.
pub const EMERALD_400: Color = Color::from_rgb8(0, 212, 146);

/// A sidebar section, the fold button and `Settings`: `rounded-xl`; the active one on
/// `sidebar-accent`, the rest `muted-foreground` with `sidebar-accent/60` on hover.
pub fn nav_item(
    p: &'static Palette,
    active: bool,
) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        let (background, text_color) = if active {
            (Some(p.sidebar_accent), p.sidebar_foreground)
        } else if hovered {
            (Some(faded(p.sidebar_accent, 0.6)), p.sidebar_foreground)
        } else {
            (None, p.muted_foreground)
        };
        button::Style {
            background: background.map(Background::Color),
            text_color,
            border: border::rounded(RADIUS_XL),
            shadow: Shadow::default(),
            snap: true,
        }
    }
}

/// A project or conversation row: `rounded-lg`; the selected one on `sidebar-accent`, the rest
/// with `sidebar-accent/50` on hover.
pub fn list_item(
    p: &'static Palette,
    active: bool,
) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        let background = if active {
            Some(p.sidebar_accent)
        } else if hovered {
            Some(faded(p.sidebar_accent, 0.5))
        } else {
            None
        };
        button::Style {
            background: background.map(Background::Color),
            text_color: if active {
                p.sidebar_foreground
            } else {
                p.muted_foreground
            },
            border: border::rounded(RADIUS),
            shadow: Shadow::default(),
            snap: true,
        }
    }
}

/// The send / stop button: `primary` on `primary-foreground`, faded when disabled.
pub fn primary(p: &'static Palette) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, status| {
        let fade = match status {
            button::Status::Disabled => 0.5,
            button::Status::Hovered | button::Status::Pressed => 0.9,
            button::Status::Active => 1.0,
        };
        button::Style {
            background: Some(faded(p.primary, fade).into()),
            text_color: p.primary_foreground,
            border: border::rounded(RADIUS_XL),
            shadow: Shadow::default(),
            snap: true,
        }
    }
}

/// The message field: transparent, `input` border, `muted-foreground` placeholder.
pub fn composer(p: &'static Palette) -> impl Fn(&Theme, text_editor::Status) -> text_editor::Style {
    move |_, status| text_editor::Style {
        background: Color::TRANSPARENT.into(),
        border: border::rounded(RADIUS_XL).width(1).color(match status {
            text_editor::Status::Focused { .. } => p.ring,
            _ => p.input,
        }),
        placeholder: p.muted_foreground,
        value: p.foreground,
        selection: faded(p.ring, 0.35),
    }
}

/// Thin scrollbars: no rail, a `border`-colored scroller.
pub fn scrollbar(p: &'static Palette) -> impl Fn(&Theme, scrollable::Status) -> scrollable::Style {
    move |_, status| {
        let scroller = match status {
            scrollable::Status::Dragged { .. } | scrollable::Status::Hovered { .. } => {
                faded(p.muted_foreground, 0.5)
            }
            scrollable::Status::Active { .. } => p.border,
        };
        let rail = scrollable::Rail {
            background: None,
            border: Border::default(),
            scroller: scrollable::Scroller {
                background: scroller.into(),
                border: border::rounded(4),
            },
        };
        scrollable::Style {
            container: container::Style::default(),
            vertical_rail: rail,
            horizontal_rail: rail,
            gap: None,
            auto_scroll: scrollable::AutoScroll {
                background: p.card.into(),
                border: border::rounded(u32::MAX).width(1).color(p.border),
                shadow: Shadow::default(),
                icon: p.muted_foreground,
            },
        }
    }
}

/// A divider: `border` (`sidebar-border` in the sidebar).
pub fn divider(color: Color) -> impl Fn(&Theme) -> rule::Style {
    move |_| rule::Style {
        color,
        radius: border::Radius::default(),
        fill_mode: rule::FillMode::Full,
        snap: true,
    }
}
