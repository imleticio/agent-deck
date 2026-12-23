use talo_app::{App, background, glass, theme, title_bar};

fn main() -> iced::Result {
    let data_dir = talo_app::data_dir(std::env::var_os("TALO_DATA_DIR"));
    let (mode, warning) = theme::mode_from_env(std::env::var_os("TALO_THEME").as_deref());
    if let Some(warning) = warning {
        eprintln!("{warning}");
    }
    // The window is created opaque or transparent, so this preference is read before the app.
    let translucent = data_dir
        .as_deref()
        .is_some_and(|dir| background::load(dir).translucent);
    let backdrop = glass::backdrop(
        translucent,
        cfg!(target_os = "macos"),
        mode,
        glass::reduce_transparency(),
    );
    iced::application(
        move || {
            let (app, task) = App::new(data_dir.clone());
            (app.with_theme(mode).with_backdrop(backdrop), task)
        },
        App::update,
        App::view,
    )
    .subscription(App::subscription)
    .theme(App::theme)
    .style(|app, _| app.window_style())
    .title("Talo")
    .window(iced::window::Settings {
        size: talo_app::WINDOW_SIZE,
        transparent: backdrop == glass::Backdrop::Glass,
        // Closing waits for a pending preference write (`Message::CloseRequested`).
        exit_on_close_request: false,
        platform_specific: title_bar::settings(),
        ..iced::window::Settings::default()
    })
    .run()
}
