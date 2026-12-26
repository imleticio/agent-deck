//! Talo backend as a plain Rust library: agents, persistence, git and GitHub.
//!
//! Extracted from Talo's original desktop shell so a native UI can call it directly.

pub mod agents;
pub mod computer;
pub mod data_dir;
pub mod database;
pub mod diff;
pub mod editors;
pub mod errors;
pub mod files;
pub mod git;
pub mod github;
pub mod local_servers;
pub mod models;
pub mod search_path;
pub mod services;
pub mod terminal_agents;
pub mod worktrees;

mod core;

pub use core::Core;
pub use data_dir::default_data_dir;
