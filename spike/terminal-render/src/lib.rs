//! HU #1 spike: `$SHELL` in a PTY, emulated by libghostty-vt and drawn by a
//! custom wgpu cell renderer inside an iced window.

pub mod app;
pub mod config;
pub mod keys;
pub mod pty;
pub mod render;
pub mod session;
pub mod term;
