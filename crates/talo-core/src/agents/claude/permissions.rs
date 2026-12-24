//! What Claude may do without asking, by the level of the message. Everything else that Claude Code
//! asks about is shown to the user.

use std::path::{Component, Path, PathBuf};

use serde_json::Value;

use super::protocol;
use crate::agents::PermissionLevel;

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

/// Whether a `can_use_tool` request is done without the user. `ask_rules`: whether their Claude Code
/// settings may have a rule to be asked.
pub(super) fn allows(
    level: PermissionLevel,
    request: &Value,
    directory: &Path,
    ask_rules: bool,
) -> bool {
    if needs_the_user(request, ask_rules) {
        return false;
    }
    match level {
        PermissionLevel::AskFirst => false,
        PermissionLevel::AcceptEdits => is_project_edit(request, directory),
        PermissionLevel::FullAccess => true,
    }
}

/// Whether only the user can answer it at any level: a question, or what they told Claude Code to
/// always ask about, with a rule or a hook.
fn needs_the_user(request: &Value, ask_rules: bool) -> bool {
    let reason = request["decision_reason_type"].as_str();
    // Of a command made of several, Claude Code does not say that a rule is for one of them, but it
    // offers no rule to allow it either. It does not for a few others, so it only counts if there
    // are rules.
    let hidden_rule = ask_rules
        && reason == Some("subcommandResults")
        && request["permission_suggestions"]
            .as_array()
            .is_none_or(Vec::is_empty);
    !request["tool_name"].is_string()
        || protocol::is_question(request)
        || request["requires_user_interaction"] == true
        || matches!(reason, Some("rule" | "hook"))
        || !request["matched_ask_rule"].is_null()
        || hidden_rule
}

/// Whether a `can_use_tool` request is an ordinary edit inside `directory`.
///
/// Claude Code gives a `decision_reason` when it asks for something special, such as its own
/// settings; those go to the user.
fn is_project_edit(request: &Value, directory: &Path) -> bool {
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
