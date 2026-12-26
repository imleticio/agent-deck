//! A terminal for iced: `$SHELL` in a PTY, emulated by libghostty-vt and
//! drawn by a custom wgpu cell renderer, as a widget any view can embed.
//! Ported from the HU #1 spike (`spike/terminal-render`).
//!
//! Start a [`TerminalSession`] with [`SessionOptions`], show it with
//! [`terminal_view`] and route its [`Event`]s back to
//! [`TerminalSession::update`].

pub mod config;
pub mod keys;
pub mod paste;
pub mod pointer;
mod processes;
pub mod pty;
pub mod render;
pub mod session;
pub mod term;
pub mod widget;

pub use paste::PastedText;
pub use pointer::{MouseAction, MouseInput};
pub use pty::{Environment, Stopper};
pub use widget::{Event, EventKind, SessionId, SessionOptions, TerminalSession, terminal_view};
