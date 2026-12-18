use talo_app::App;

fn main() -> iced::Result {
    let data_dir = talo_app::data_dir(std::env::var_os("TALO_DATA_DIR"));
    iced::application(move || App::new(data_dir.clone()), App::update, App::view)
        .subscription(App::subscription)
        .title("Talo")
        .window_size((1100.0, 700.0))
        .run()
}
