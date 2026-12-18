use talo_app::{App, theme};

fn main() -> iced::Result {
    let data_dir = talo_app::data_dir(std::env::var_os("TALO_DATA_DIR"));
    let (mode, warning) = theme::mode_from_env(std::env::var_os("TALO_THEME").as_deref());
    if let Some(warning) = warning {
        eprintln!("{warning}");
    }
    iced::application(
        move || {
            let (app, task) = App::new(data_dir.clone());
            (app.with_theme(mode), task)
        },
        App::update,
        App::view,
    )
    .subscription(App::subscription)
    .theme(App::theme)
    .title("Talo")
    .window_size((1100.0, 700.0))
    .run()
}
