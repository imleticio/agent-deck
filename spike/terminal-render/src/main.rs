use terminal_render::app::{self, App};
use terminal_render::config::{self, Paths};
use terminal_render::render::Fonts;

/// `--print-config` prints the effective config and where each value came
/// from, then exits without opening a window (S14). Config warnings go to
/// stderr (and on screen in the window, S15).
fn main() -> iced::Result {
    let config = config::load(&Paths::from_env());
    for warning in &config.warnings {
        eprintln!("{warning}");
    }
    if std::env::args().skip(1).any(|arg| arg == "--print-config") {
        print!("{}", config.print());
        return Ok(());
    }
    let fonts = Fonts::new(&config.font_family.value, config.font_size.value);
    let size = app::window_size(&fonts);
    iced::application(move || App::boot(fonts.clone(), config.clone()), App::update, App::view)
        .title("agent-deck · terminal-render spike")
        .subscription(App::subscription)
        .window_size(size)
        .run()
}
