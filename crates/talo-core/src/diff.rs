//! What changed in the folder of a thread.

use std::path::PathBuf;

use crate::errors::AppResult;

/// Which changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Scope {
    /// Those of the index, those that are not in it and the new files, against `HEAD`.
    #[default]
    Uncommitted,
    /// The commits of the branch since it left its base.
    Branch,
    /// Both together.
    All,
}

/// How many lines [`Scope::All`] adds and removes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Totals {
    /// What it is compared with, as `origin/main`.
    pub base: String,
    pub added: u64,
    pub removed: u64,
}

/// `None`: no base was found.
pub async fn totals(_folder: PathBuf) -> AppResult<Option<Totals>> {
    Ok(None)
}
