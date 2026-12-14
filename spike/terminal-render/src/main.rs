use terminal_render::app::{self, App};
use terminal_render::render::Fonts;

fn main() -> iced::Result {
    let fonts = Fonts::load();
    let size = app::window_size(&fonts);
    iced::application(move || App::boot(fonts.clone()), App::update, App::view)
        .title("agent-deck · terminal-render spike")
        .subscription(App::subscription)
        .window_size(size)
        .run()
}
