//! The models of the user's Claude Code, from its answer to `initialize`: no message is sent.

use std::ffi::OsString;
use std::path::Path;
use std::process::Stdio;

use serde_json::Value;
use tokio::time::timeout;

use super::live::write;
use super::{CHECK_TIMEOUT, PROVIDER, command, protocol};
use crate::agents::{AgentModel, MODELS_UNKNOWN};
use crate::errors::{AppError, AppResult};

/// Claude's own entry for the model of its settings: the app has it as no choice.
const DEFAULT: &str = "default";

pub(super) async fn ask(program: &OsString, directory: &Path) -> AppResult<Vec<AgentModel>> {
    timeout(CHECK_TIMEOUT, answer(program, directory))
        .await
        .ok()
        .flatten()
        .ok_or_else(|| AppError::new(MODELS_UNKNOWN, "Claude Code did not give its models"))
}

async fn answer(program: &OsString, directory: &Path) -> Option<Vec<AgentModel>> {
    let mut child = command(program)
        .await
        .args(["--print", "--verbose"])
        .args(["--input-format", "stream-json"])
        .args(["--output-format", "stream-json"])
        // It is only a question: nothing of the user's runs for it, and it leaves no session.
        .args(["--settings", r#"{"disableAllHooks":true}"#])
        .args(["--strict-mcp-config", "--no-session-persistence"])
        .current_dir(directory)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .ok()?;
    // Without more input it ends once it answered.
    write(&mut child.stdin.take()?, &protocol::initialize()).await;
    let output = child.wait_with_output().await.ok()?;
    String::from_utf8_lossy(&output.stdout).lines().find_map(list)
}

/// The models in the answer to `initialize`, in Claude's order.
fn list(line: &str) -> Option<Vec<AgentModel>> {
    let line: Value = serde_json::from_str(line).ok()?;
    if line["type"] != "control_response" {
        return None;
    }
    let models = line["response"]["response"]["models"].as_array()?;
    Some(models.iter().filter_map(model).collect())
}

fn model(model: &Value) -> Option<AgentModel> {
    let id = model["value"].as_str().filter(|id| *id != DEFAULT)?;
    let levels = model["supportedEffortLevels"].as_array();
    Some(AgentModel {
        provider_id: PROVIDER.to_owned(),
        provider_name: "Claude".to_owned(),
        model_id: id.to_owned(),
        name: model["displayName"].as_str().unwrap_or(id).to_owned(),
        variants: levels
            .into_iter()
            .flatten()
            .filter_map(|level| level.as_str().map(str::to_owned))
            .collect(),
        older: model["overflow"] == true,
    })
}
