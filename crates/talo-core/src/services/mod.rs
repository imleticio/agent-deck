pub mod chat_background;
pub mod persistence;

use serde::Serialize;

#[derive(Serialize)]
pub struct AppInfo {
    name: &'static str,
    version: &'static str,
}

pub fn get_app_info() -> AppInfo {
    AppInfo {
        name: "Talo",
        version: env!("CARGO_PKG_VERSION"),
    }
}
pub mod activity;
pub mod agent;
pub mod images;
pub mod prompt_context;
mod saved_turns;
pub mod thread_state;
pub mod turns;
