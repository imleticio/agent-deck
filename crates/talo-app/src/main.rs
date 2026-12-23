use talo_app::startup::{self, Folders, Start};
use talo_app::{App, background, glass, instance, theme, title_bar};

fn main() -> iced::Result {
    let folders = Folders::from_env(
        std::env::var_os("AGENT_DECK_DATA_DIR"),
        std::env::var_os("TALO_DATA_DIR"),
    );
    let folders = match folders {
        Ok(folders) => folders,
        Err(message) => {
            eprintln!("{message}");
            std::process::exit(2);
        }
    };
    let startup = match startup::start(folders) {
        Start::Open(startup) => startup,
        Start::AlreadyRunning => {
            println!("{}", instance::ALREADY_RUNNING);
            return Ok(());
        }
    };
    // Held until the process ends, whatever iced does with the closure that owns `startup`.
    let _lock = startup.instance.as_ref().map(|it| it.lock().clone());
    let (mode, warning) = theme::mode_from_env(std::env::var_os("AGENT_DECK_THEME").as_deref());
    if let Some(warning) = warning {
        eprintln!("{warning}");
    }
    // The window is created opaque or transparent, so this preference is read before the app.
    let translucent = startup
        .data_dir()
        .is_some_and(|dir| background::load(dir).translucent);
    let backdrop = glass::backdrop(
        translucent,
        cfg!(target_os = "macos"),
        mode,
        glass::reduce_transparency(),
    );
    iced::application(
        move || {
            let (app, task) = App::from_startup(&startup, true);
            (app.with_theme(mode).with_backdrop(backdrop), task)
        },
        App::update,
        App::view,
    )
    .subscription(App::subscription)
    .theme(App::theme)
    .style(|app, _| app.window_style())
    .title(talo_app::TITLE)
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
