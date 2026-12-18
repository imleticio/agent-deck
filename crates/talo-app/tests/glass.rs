//! HU #15 S6 (CA6): the macOS glass behind the window, or the solid `sidebar` color.

use iced::Color;
use talo_app::glass::{self, Backdrop};
use talo_app::theme::{self, Mode};

#[test]
fn s6_glass_only_on_macos_in_dark_without_reduce_transparency() {
    assert_eq!(glass::backdrop(true, Mode::Dark, false), Backdrop::Glass);
    // "Reducir transparencia" on: the solid sidebar color.
    assert_eq!(glass::backdrop(true, Mode::Dark, true), Backdrop::Solid);
    // Talo turns its glass on only in dark mode.
    assert_eq!(glass::backdrop(true, Mode::Light, false), Backdrop::Solid);
    assert_eq!(glass::backdrop(false, Mode::Dark, false), Backdrop::Solid);
    assert_eq!(glass::backdrop(false, Mode::Light, true), Backdrop::Solid);
}

fn app(backdrop: Option<Backdrop>) -> (tempfile::TempDir, talo_app::App) {
    let dir = tempfile::tempdir().unwrap();
    let (app, _) = talo_app::App::without_agent_check(Some(dir.path().to_path_buf()));
    let app = match backdrop {
        Some(backdrop) => app.with_backdrop(backdrop),
        None => app,
    };
    (dir, app)
}

#[test]
fn s6_without_glass_the_window_and_sidebar_are_the_solid_sidebar_color() {
    // The default (tests, other platforms, Reduce Transparency).
    for backdrop in [None, Some(Backdrop::Solid)] {
        let (_dir, app) = app(backdrop);
        assert_eq!(app.shell_fill(), theme::DARK.sidebar);
        assert_eq!(app.window_style().background_color, theme::DARK.background);
    }
}

#[test]
fn s6_with_glass_the_window_is_transparent_and_the_sidebar_lets_it_through() {
    let (_dir, app) = app(Some(Backdrop::Glass));
    assert_eq!(app.window_style().background_color, Color::TRANSPARENT);
    // Talo's `html.window-glass.dark .talo-shell`: rgb(13 15 20 / 0.85).
    assert_eq!(app.shell_fill(), Color::from_rgba8(13, 15, 20, 0.85));
    assert_eq!(app.window_style().text_color, theme::DARK.foreground);
}
