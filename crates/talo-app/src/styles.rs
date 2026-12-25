//! Widget styles from the app's tokens ([`crate::theme`]), so no widget keeps iced's default look.
//!
//! Each function takes the app's [`Palette`] and returns the style closure for one widget kind,
//! after the Tailwind classes of Talo's `app-shell.tsx` and `src/index.css`.

use iced::overlay::menu;
use iced::widget::{
    button, container, pick_list, rule, scrollable, slider, text_editor, text_input, toggler,
};
use iced::{Background, Border, Color, Shadow, Theme, border};

use crate::theme::{Palette, RADIUS, RADIUS_2XL, RADIUS_SM, RADIUS_XL};

/// `color` with its alpha scaled by `a` (Tailwind's opacity modifier, as in `/75`).
fn faded(color: Color, a: f32) -> Color {
    Color {
        a: color.a * a,
        ..color
    }
}

/// `color` (with its alpha) composited over the opaque `base` in sRGB, as CSS does, giving an
/// opaque color. iced's wgpu renderer blends alpha in linear space, where a light color at 5 %
/// looks several times brighter than in the browser; so translucent Talo tokens and opacity
/// modifiers are composited here over the surface they sit on.
pub fn over(base: Color, color: Color) -> Color {
    let mix = |b: f32, c: f32| b + (c - b) * color.a;
    Color::from_rgb(
        mix(base.r, color.r),
        mix(base.g, color.g),
        mix(base.b, color.b),
    )
}

/// [`over`] with `color` at opacity `a` (Tailwind's `color/NN` on `base`).
pub fn mix(base: Color, color: Color, a: f32) -> Color {
    over(base, faded(color, a))
}

/// What the sidebar sits on: the solid `sidebar` color, or (glass) Talo's translucent tint over
/// the macOS glass ([`crate::glass`]). Colors drawn on it are composited in sRGB over its color
/// and keep its alpha, so the glass shows through them as much as through the sidebar itself.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Surface {
    pub color: Color,
    pub alpha: f32,
}

impl Surface {
    /// The fill of the surface itself.
    pub fn fill(self) -> Color {
        Color {
            a: self.alpha,
            ..self.color
        }
    }

    /// `color` (with its alpha) on this surface: [`over`] its color, at its alpha.
    pub fn on(self, color: Color) -> Color {
        Color {
            a: self.alpha,
            ..over(self.color, color)
        }
    }

    /// [`Surface::on`] with `color` at opacity `a`.
    pub fn mix(self, color: Color, a: f32) -> Color {
        self.on(faded(color, a))
    }

    /// An opaque text or icon color: `color` at opacity `a` over the surface's color.
    pub fn text(self, color: Color, a: f32) -> Color {
        mix(self.color, color, a)
    }
}

/// The message field card's fill, `card` at 84 % on `background`; the base of what sits on it.
fn composer_fill(p: &Palette) -> Color {
    mix(p.background, p.card, 0.84)
}

/// Only a text color, for the texts and icons inside (no background).
pub fn tinted(color: Color) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        text_color: Some(color),
        ..container::Style::default()
    }
}

/// The window under the sidebar: `sidebar`, or the glass tint.
pub fn shell(p: &'static Palette, surface: Surface) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        text_color: Some(p.sidebar_foreground),
        background: Some(surface.fill().into()),
        ..container::Style::default()
    }
}

/// The chat's side of the window: flat, opaque also over the glass.
pub fn pane(p: &'static Palette) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        text_color: Some(p.foreground),
        background: Some(p.background.into()),
        snap: true,
        ..container::Style::default()
    }
}

/// An error or notice banner: Talo's `rounded-xl border-destructive/30 bg-destructive/10`.
pub fn banner(p: &'static Palette) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        text_color: Some(p.foreground),
        background: Some(mix(p.background, p.destructive, 0.1).into()),
        border: border::rounded(RADIUS_XL)
            .width(1)
            .color(mix(p.background, p.destructive, 0.3)),
        ..container::Style::default()
    }
}

/// The agent's status dot, in its state's color.
pub fn dot(color: Color) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: Some(color.into()),
        border: border::rounded(3),
        ..container::Style::default()
    }
}

/// The card of a request over the message field: a border of its state's `color` on a faint fill of
/// it.
pub fn request(p: &'static Palette, color: Color) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        text_color: Some(p.foreground),
        background: Some(mix(p.background, color, 0.06).into()),
        border: border::rounded(RADIUS_XL)
            .width(1)
            .color(mix(p.background, color, 0.35)),
        ..container::Style::default()
    }
}

/// An answer to choose in a question: a border, of the accent when it is marked.
pub fn option(p: &'static Palette, marked: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        let edge = if marked { p.primary } else { over(p.background, p.border) };
        button::Style {
            background: hovered.then(|| over(p.background, p.accent).into()),
            text_color: p.foreground,
            border: border::rounded(RADIUS).width(1).color(edge),
            shadow: Shadow::default(),
            snap: true,
        }
    }
}

/// The mark of an answer: the accent when it is chosen, `round` if only one can be.
pub fn mark(p: &'static Palette, marked: bool, round: bool) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: marked.then(|| p.primary.into()),
        border: border::rounded(if round { RADIUS } else { RADIUS_SM })
            .width(1)
            .color(if marked { p.primary } else { p.muted_foreground }),
        ..container::Style::default()
    }
}

/// The field of an answer: `background`, an `input` border, the accent with the focus.
pub fn answer_field(
    p: &'static Palette,
) -> impl Fn(&Theme, text_input::Status) -> text_input::Style {
    move |_, status| {
        let edge = match status {
            text_input::Status::Focused { .. } => p.ring,
            _ => over(p.background, p.input),
        };
        text_input::Style {
            background: p.background.into(),
            border: border::rounded(RADIUS).width(1).color(edge),
            icon: p.muted_foreground,
            placeholder: p.muted_foreground,
            value: p.foreground,
            selection: faded(p.ring, 0.35),
        }
    }
}

/// A field of several lines on the pane, as [`answer_field`].
pub fn text_area(
    p: &'static Palette,
) -> impl Fn(&Theme, text_editor::Status) -> text_editor::Style {
    move |_, status| {
        let edge = match status {
            text_editor::Status::Focused { .. } => p.ring,
            _ => over(p.background, p.input),
        };
        text_editor::Style {
            background: p.background.into(),
            border: border::rounded(RADIUS).width(1).color(edge),
            placeholder: p.muted_foreground,
            value: p.foreground,
            selection: faded(p.ring, 0.35),
        }
    }
}

/// A row or a small button on the pane: nothing until the mouse is on it.
pub fn quiet(p: &'static Palette) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, status| {
        let wash = match status {
            button::Status::Hovered => Some(0.06),
            button::Status::Pressed => Some(0.1),
            button::Status::Active | button::Status::Disabled => None,
        };
        button::Style {
            background: wash.map(|wash| mix(p.background, p.foreground, wash).into()),
            text_color: if wash.is_some() { p.foreground } else { p.muted_foreground },
            border: border::rounded(RADIUS),
            shadow: Shadow::default(),
            snap: true,
        }
    }
}

/// The main button of a card (`Approve`): on the accent, softer on hover, faded when it is disabled.
pub fn primary(p: &'static Palette) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, status| {
        let fill = match status {
            button::Status::Hovered | button::Status::Pressed => {
                mix(p.background, p.primary, 0.88)
            }
            button::Status::Active => p.primary,
            button::Status::Disabled => mix(p.background, p.primary, 0.4),
        };
        button::Style {
            background: Some(fill.into()),
            text_color: if status == button::Status::Disabled {
                mix(fill, p.primary_foreground, 0.6)
            } else {
                p.primary_foreground
            },
            border: border::rounded(RADIUS),
            shadow: Shadow::default(),
            snap: true,
        }
    }
}

/// A Settings switch: the accent when on, `muted` with a border when off.
pub fn toggle(p: &'static Palette) -> impl Fn(&Theme, toggler::Status) -> toggler::Style {
    move |_, status| {
        let on = match status {
            toggler::Status::Active { is_toggled }
            | toggler::Status::Hovered { is_toggled }
            | toggler::Status::Disabled { is_toggled } => is_toggled,
        };
        let (background, border, foreground) = if on {
            (p.primary, p.primary, p.primary_foreground)
        } else {
            let base = settings_fill(p);
            (p.muted, over(base, p.border), p.muted_foreground)
        };
        toggler::Style {
            background: background.into(),
            background_border_width: 1.0,
            background_border_color: border,
            foreground: foreground.into(),
            foreground_border_width: 0.0,
            foreground_border_color: Color::TRANSPARENT,
            text_color: Some(p.foreground),
            border_radius: None,
            padding_ratio: 0.15,
        }
    }
}

/// The sidebar button and `Settings`: `rounded-xl`; the active one on
/// `sidebar-accent`, the rest `muted-foreground` with `sidebar-accent/60` on hover.
pub fn nav_item(
    p: &'static Palette,
    surface: Surface,
    active: bool,
) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        let (background, text_color) = if active {
            (Some(surface.on(p.sidebar_accent)), p.sidebar_foreground)
        } else if hovered {
            (
                Some(surface.mix(p.sidebar_accent, 0.6)),
                p.sidebar_foreground,
            )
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
    surface: Surface,
    active: bool,
) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        let background = if active {
            Some(surface.on(p.sidebar_accent))
        } else if hovered {
            Some(surface.mix(p.sidebar_accent, 0.5))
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

/// A small button over a row of the sidebar, whose text it covers: `sidebar-accent`, bordered.
pub fn row_action(
    p: &'static Palette,
    surface: Surface,
) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, status| {
        // Opaque also over the glass.
        let base = over(surface.color, p.sidebar_accent);
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        button::Style {
            background: Some(Background::Color(if hovered {
                over(base, p.accent)
            } else {
                base
            })),
            text_color: p.sidebar_foreground,
            border: border::rounded(RADIUS).width(1).color(over(base, p.border)),
            shadow: Shadow::default(),
            snap: true,
        }
    }
}

/// A menu over the window: `card`, bordered.
pub fn menu(p: &'static Palette) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        text_color: Some(p.foreground),
        background: Some(p.card.into()),
        border: border::rounded(RADIUS).width(1).color(over(p.card, p.border)),
        ..container::Style::default()
    }
}

/// An option of a [`menu`], on `accent` when the keyboard or the mouse is on it.
pub fn menu_item(
    p: &'static Palette,
    marked: bool,
) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        let background = if marked {
            Some(over(p.card, p.accent).into())
        } else {
            hovered.then(|| mix(p.card, p.accent, 0.5).into())
        };
        button::Style {
            background,
            text_color: p.foreground,
            border: border::rounded(crate::theme::RADIUS_MD),
            shadow: Shadow::default(),
            snap: true,
        }
    }
}

/// The keys that choose an option of a [`menu`].
pub fn keys(p: &'static Palette) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        text_color: Some(p.muted_foreground),
        background: Some(over(p.card, p.border).into()),
        border: border::rounded(crate::theme::RADIUS_SM),
        ..container::Style::default()
    }
}

/// A text button on the chat (the draft's repository control): no background, `muted-foreground`,
/// `foreground` on hover (Talo's `text-muted-foreground hover:text-foreground`).
pub fn ghost(p: &'static Palette) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, status| button::Style {
        background: None,
        text_color: match status {
            button::Status::Hovered | button::Status::Pressed => p.foreground,
            button::Status::Active | button::Status::Disabled => p.muted_foreground,
        },
        border: border::rounded(RADIUS),
        shadow: Shadow::default(),
        snap: true,
    }
}

/// The button that deletes something: `destructive`, at half opacity when disabled.
pub fn danger(p: &'static Palette) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, status| {
        let background = match status {
            button::Status::Hovered | button::Status::Pressed => {
                mix(p.background, p.destructive, 0.9)
            }
            button::Status::Active => p.destructive,
            button::Status::Disabled => mix(p.background, p.destructive, 0.5),
        };
        button::Style {
            background: Some(Background::Color(background)),
            text_color: Color::WHITE,
            border: border::rounded(RADIUS),
            shadow: Shadow::default(),
            snap: true,
        }
    }
}

/// The round send button: a 32 px `foreground` circle with a `background` glyph, faded when
/// disabled.
pub fn send(p: &'static Palette) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, status| {
        let fade = match status {
            button::Status::Disabled => 0.6,
            button::Status::Hovered | button::Status::Pressed => 0.9,
            button::Status::Active => 1.0,
        };
        button::Style {
            background: Some(mix(composer_fill(p), p.foreground, fade).into()),
            text_color: p.background,
            border: border::rounded(16),
            shadow: Shadow::default(),
            snap: true,
        }
    }
}

/// The round button that stops the reply: a red 32 px circle with a white square.
pub fn stop(p: &'static Palette) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, status| {
        let fade = match status {
            button::Status::Hovered | button::Status::Pressed => 0.9,
            button::Status::Active | button::Status::Disabled => 1.0,
        };
        button::Style {
            background: Some(mix(composer_fill(p), p.destructive, fade).into()),
            text_color: Color::WHITE,
            border: border::rounded(16),
            shadow: Shadow::default(),
            snap: true,
        }
    }
}

/// The message field inside its card: no background or border of its own; the placeholder in
/// `muted-foreground` at 80 %, or with a haze `foreground` at 94 %.
pub fn composer(
    p: &'static Palette,
    haze: bool,
) -> impl Fn(&Theme, text_editor::Status) -> text_editor::Style {
    move |_, _| text_editor::Style {
        background: Color::TRANSPARENT.into(),
        border: Border::default(),
        placeholder: if haze {
            mix(p.background, p.foreground, 0.94)
        } else {
            mix(composer_fill(p), p.muted_foreground, 0.8)
        },
        value: p.foreground,
        selection: faded(p.ring, 0.35),
    }
}

/// The box of a search: a faint fill of `foreground`.
pub fn search_box(p: &'static Palette) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        text_color: Some(p.foreground),
        background: Some(mix(p.background, p.foreground, 0.06).into()),
        border: border::rounded(RADIUS),
        ..container::Style::default()
    }
}

/// A field inside a box that is drawn apart: only its text.
pub fn bare_field(p: &'static Palette) -> impl Fn(&Theme, text_input::Status) -> text_input::Style {
    move |_, _| text_input::Style {
        background: Color::TRANSPARENT.into(),
        border: Border::default(),
        icon: p.muted_foreground,
        placeholder: p.muted_foreground,
        value: p.foreground,
        selection: faded(p.ring, 0.35),
    }
}

/// The title of a thread as a field: on `background` with an `input` border, `ring` with the focus.
pub fn title_field(
    p: &'static Palette,
) -> impl Fn(&Theme, text_input::Status) -> text_input::Style {
    move |_, status| {
        let focused = matches!(status, text_input::Status::Focused { .. });
        let edge = if focused { p.ring } else { p.input };
        text_input::Style {
            background: p.background.into(),
            border: border::rounded(RADIUS)
                .width(1)
                .color(over(p.background, edge)),
            icon: p.muted_foreground,
            placeholder: p.muted_foreground,
            value: p.foreground,
            selection: faded(p.ring, 0.35),
        }
    }
}

/// The message field's card: `card` at 84 %, `input` border, radius `2xl`, a soft drop shadow.
/// With a haze (`haze_fill`: the opacity of `background`), Talo's translucent composer: the haze
/// shows through, the border is `foreground` at 16 %, and the shadow is lighter.
pub fn composer_card(
    p: &'static Palette,
    haze_fill: Option<f32>,
) -> impl Fn(&Theme) -> container::Style {
    move |_| match haze_fill {
        Some(alpha) => container::Style {
            text_color: Some(p.foreground),
            background: Some(faded(p.background, alpha).into()),
            border: border::rounded(RADIUS_2XL)
                .width(1)
                .color(mix(p.background, p.foreground, 0.16)),
            shadow: Shadow {
                color: Color::from_rgba(0.0, 0.0, 0.0, 0.38),
                offset: iced::Vector::new(0.0, 18.0),
                blur_radius: 36.0,
            },
            snap: true,
        },
        None => container::Style {
            text_color: Some(p.foreground),
            background: Some(composer_fill(p).into()),
            border: border::rounded(RADIUS_2XL)
                .width(1)
                .color(over(composer_fill(p), p.input)),
            shadow: Shadow {
                color: Color::from_rgba(0.0, 0.0, 0.0, 0.35),
                offset: iced::Vector::new(0.0, 12.0),
                blur_radius: 24.0,
            },
            snap: true,
        },
    }
}

/// My message: `secondary` at 78 %, radius `2xl`.
pub fn bubble(p: &Palette) -> container::Style {
    container::Style {
        text_color: Some(p.foreground),
        background: Some(mix(p.background, p.secondary, 0.78).into()),
        border: border::rounded(RADIUS_2XL),
        ..container::Style::default()
    }
}

/// A code block of a reply: `foreground` at 5 %, a 1 px `border`, radius 8.
pub fn code_block(p: &'static Palette) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        text_color: Some(p.foreground),
        background: Some(mix(p.background, p.foreground, 0.05).into()),
        border: border::rounded(RADIUS)
            .width(1)
            .color(over(p.background, p.border)),
        ..container::Style::default()
    }
}

/// Thin scrollbars: no rail, a `border`-colored scroller.
pub fn scrollbar(p: &'static Palette) -> impl Fn(&Theme, scrollable::Status) -> scrollable::Style {
    move |_, status| {
        let scroller = match status {
            scrollable::Status::Dragged { .. } | scrollable::Status::Hovered { .. } => {
                mix(p.background, p.muted_foreground, 0.5)
            }
            scrollable::Status::Active { .. } => over(p.background, p.border),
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
                border: border::rounded(u32::MAX)
                    .width(1)
                    .color(over(p.background, p.border)),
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

/// A Settings card: Talo's `rounded-xl border border-border bg-card/60`.
pub fn settings_card(p: &'static Palette) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        text_color: Some(p.foreground),
        background: Some(mix(p.background, p.card, 0.6).into()),
        border: border::rounded(RADIUS_XL)
            .width(1)
            .color(over(p.background, p.border)),
        ..container::Style::default()
    }
}

/// The fill of a Settings card, the base of what sits on it.
fn settings_fill(p: &Palette) -> Color {
    mix(p.background, p.card, 0.6)
}

/// A bordered button on a Settings card (`Choose image`, `Show conversation`): Talo's
/// `rounded-lg border border-border hover:bg-accent`, at half opacity when disabled.
pub fn outline(p: &'static Palette) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, status| {
        let base = settings_fill(p);
        let (background, text_color) = match status {
            button::Status::Hovered | button::Status::Pressed => {
                (Some(over(base, p.accent)), p.foreground)
            }
            button::Status::Active => (None, p.foreground),
            button::Status::Disabled => (None, mix(base, p.foreground, 0.5)),
        };
        button::Style {
            background: background.map(Background::Color),
            text_color,
            border: border::rounded(RADIUS).width(1).color(over(base, p.border)),
            shadow: Shadow::default(),
            snap: true,
        }
    }
}

/// Talo's `Show in chat` select: `rounded-lg border border-border bg-background text-xs`.
pub fn select(p: &'static Palette) -> impl Fn(&Theme, pick_list::Status) -> pick_list::Style {
    move |_, status| pick_list::Style {
        text_color: p.foreground,
        placeholder_color: p.muted_foreground,
        handle_color: p.muted_foreground,
        background: p.background.into(),
        border: border::rounded(RADIUS).width(1).color(match status {
            pick_list::Status::Opened { .. } => p.ring,
            pick_list::Status::Active | pick_list::Status::Hovered => over(p.background, p.border),
        }),
    }
}

/// The select's open menu: `popover` colors (`card` here), the chosen option on `accent`.
pub fn select_menu(p: &'static Palette) -> impl Fn(&Theme) -> menu::Style {
    move |_| menu::Style {
        background: p.card.into(),
        border: border::rounded(RADIUS).width(1).color(over(p.card, p.border)),
        text_color: p.foreground,
        selected_text_color: p.foreground,
        selected_background: over(p.card, p.accent).into(),
        shadow: Shadow::default(),
    }
}

/// A Settings slider: Talo's `accent-foreground` range input, `foreground` up to the handle and
/// `muted` after it, with a round `foreground` handle.
pub fn range(p: &'static Palette) -> impl Fn(&Theme, slider::Status) -> slider::Style {
    move |_, status| {
        let radius = match status {
            slider::Status::Active => 7.0,
            slider::Status::Hovered | slider::Status::Dragged => 8.0,
        };
        slider::Style {
            rail: slider::Rail {
                backgrounds: (p.foreground.into(), over(settings_fill(p), p.muted).into()),
                width: 4.0,
                border: border::rounded(2),
            },
            handle: slider::Handle {
                shape: slider::HandleShape::Circle { radius },
                background: p.foreground.into(),
                border_width: 0.0,
                border_color: Color::TRANSPARENT,
            },
        }
    }
}

/// A button over the messages: opaque, with a border and a shadow.
pub fn floating(p: &'static Palette) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, status| {
        let base = composer_fill(p);
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        button::Style {
            background: Some(if hovered { over(base, p.accent) } else { base }.into()),
            text_color: p.foreground,
            border: border::rounded(RADIUS_2XL)
                .width(1)
                .color(over(base, p.border)),
            shadow: Shadow {
                color: Color::from_rgba(0.0, 0.0, 0.0, 0.35),
                offset: iced::Vector::new(0.0, 4.0),
                blur_radius: 12.0,
            },
            snap: true,
        }
    }
}

/// The haze preview: Talo's `rounded-xl border border-border bg-background`.
pub fn preview(p: &'static Palette) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        text_color: Some(p.foreground),
        background: Some(p.background.into()),
        border: border::rounded(RADIUS_XL)
            .width(1)
            .color(over(p.background, p.border)),
        ..container::Style::default()
    }
}

/// The place of a thumbnail: `foreground` at 5 %, radius 8.
pub fn picture(p: &'static Palette) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: Some(mix(p.background, p.foreground, 0.05).into()),
        border: border::rounded(RADIUS),
        ..container::Style::default()
    }
}

/// The `×` over a thumbnail: dark in both themes, to be seen on any image.
pub fn remove_image() -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, status| button::Style {
        background: Some(Background::Color(match status {
            button::Status::Hovered | button::Status::Pressed => Color::BLACK,
            button::Status::Active | button::Status::Disabled => {
                Color::from_rgba(0.0, 0.0, 0.0, 0.65)
            }
        })),
        text_color: Color::WHITE,
        border: border::rounded(9),
        shadow: Shadow::default(),
        snap: true,
    }
}

/// A line of the diff that was added or removed: a wash of its `color`.
pub fn line_wash(p: &Palette, color: Color) -> Color {
    mix(p.background, color, 0.13)
}

/// The lines that are left out between those of the diff.
pub fn diff_note(p: &Palette) -> Color {
    mix(p.background, p.foreground, 0.03)
}

/// The heading of a file in the diff, which folds it. Opaque: its lines go behind it.
pub fn diff_heading(p: &'static Palette) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        let fill = mix(p.background, p.foreground, if hovered { 0.1 } else { 0.06 });
        button::Style {
            background: Some(fill.into()),
            text_color: p.foreground,
            border: Border::default(),
            shadow: Shadow::default(),
            snap: true,
        }
    }
}

/// A scope of the diff: its mark is drawn behind it.
pub fn segment(p: &'static Palette, active: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        button::Style {
            background: None,
            text_color: if active || hovered { p.foreground } else { p.muted_foreground },
            border: Border::default(),
            shadow: Shadow::default(),
            snap: true,
        }
    }
}

/// A card over the messages: `card`, with a soft shadow.
pub fn floating_card(p: &Palette) -> container::Style {
    container::Style {
        text_color: Some(p.foreground),
        background: Some(p.card.into()),
        border: border::rounded(RADIUS_XL).width(1).color(over(p.card, p.border)),
        shadow: Shadow {
            color: Color::from_rgba(0.0, 0.0, 0.0, 0.3),
            offset: iced::Vector::new(0.0, 6.0),
            blur_radius: 20.0,
        },
        snap: true,
    }
}

/// A row of a [`floating_card`], also with its menu `open`; `muted-foreground` when it cannot be pressed.
pub fn card_row(p: &'static Palette, open: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, status| {
        let wash = match status {
            button::Status::Pressed => Some(over(p.card, mix(p.accent, p.foreground, 0.05))),
            button::Status::Hovered => Some(over(p.card, p.accent)),
            _ => open.then(|| over(p.card, p.accent)),
        };
        button::Style {
            background: wash.map(Background::Color),
            text_color: match status {
                button::Status::Disabled => p.muted_foreground,
                _ => p.foreground,
            },
            border: border::rounded(RADIUS),
            shadow: Shadow::default(),
            snap: true,
        }
    }
}
