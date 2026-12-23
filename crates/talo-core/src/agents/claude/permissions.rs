//! What Claude may do without asking: edit files inside the chat's folder. Everything else that
//! Claude Code asks about is shown to the user.

use std::path::{Component, Path, PathBuf};

use serde_json::Value;

/// Folders and files that change how git, Claude Code, an editor or the shell behave, so an edit
/// there could make something run later without asking.
const SENSITIVE: [&str; 9] = [
    ".git",
    ".claude",
    ".vscode",
    ".idea",
    ".husky",
    ".mcp.json",
    ".envrc",
    "claude.md",
    "claude.local.md",
];

/// Whether a `can_use_tool` request is an ordinary edit inside `directory`.
///
/// Claude Code gives a `decision_reason` when it asks for something special (its own settings,
/// a rule of the user's); those always go to the user.
pub(super) fn is_project_edit(request: &Value, directory: &Path) -> bool {
    if !request["decision_reason"].is_null() {
        return false;
    }
    let path = match request["tool_name"].as_str() {
        Some("Write" | "Edit" | "MultiEdit") => &request["input"]["file_path"],
        Some("NotebookEdit") => &request["input"]["notebook_path"],
        _ => return false,
    };
    path.as_str()
        .is_some_and(|path| is_inside(Path::new(path), directory))
}

/// Whether writing to `path` stays in `directory` once links are followed.
///
/// Only an absolute path, as Claude Code documents them: it expands `~`, and one relative to
/// another folder would be misread here.
fn is_inside(path: &Path, directory: &Path) -> bool {
    if !path.is_absolute() {
        return false;
    }
    let Ok(directory) = directory.canonicalize() else {
        return false;
    };
    let Some(path) = resolve(path) else {
        return false;
    };
    path.strip_prefix(&directory).is_ok_and(|inside| {
        !inside.as_os_str().is_empty()
            && !inside.components().any(|part| {
                part.as_os_str().to_str().is_none_or(|name| {
                    // Folded like macOS file names, where `ſ` also stands for `s`.
                    SENSITIVE.contains(&name.to_uppercase().to_lowercase().as_str())
                })
            })
    })
}

/// `path` with its links followed; what does not exist yet is kept as it is. `None` if it cannot
/// be told where it ends: a `..`, or a link that leads nowhere.
fn resolve(path: &Path) -> Option<PathBuf> {
    if path
        .components()
        .any(|part| matches!(part, Component::ParentDir))
    {
        return None;
    }
    let mut existing = path;
    while existing.symlink_metadata().is_err() {
        existing = existing.parent()?;
    }
    let missing = path.strip_prefix(existing).ok()?;
    let mut resolved = existing.canonicalize().ok()?;
    if !missing.as_os_str().is_empty() {
        resolved.push(missing);
    }
    Some(resolved)
}
