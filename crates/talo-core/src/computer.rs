//! What this computer is called.

use std::ffi::CStr;
use std::process::Stdio;
use std::time::Duration;

use crate::search_path;

/// How long macOS may take to say it.
const LIMIT: Duration = Duration::from_secs(5);

/// Its name in System Settings, or the one it has in the network.
pub async fn name() -> String {
    given().await.unwrap_or_else(|| {
        let host = host().unwrap_or_default();
        let host = host.strip_suffix(".local").unwrap_or(&host);
        if host.is_empty() { "This computer".to_owned() } else { host.to_owned() }
    })
}

async fn given() -> Option<String> {
    let mut command = search_path::system_command("scutil").await;
    command.args(["--get", "ComputerName"]).stdin(Stdio::null()).kill_on_drop(true);
    let output = tokio::time::timeout(LIMIT, command.output()).await.ok()?.ok()?;
    let name = String::from_utf8(output.stdout).ok()?.trim().to_owned();
    (output.status.success() && !name.is_empty()).then_some(name)
}

fn host() -> Option<String> {
    let mut name = [0u8; 256];
    // SAFETY: it writes at most the length it is given, and the last byte stays 0.
    let result = unsafe { libc::gethostname(name.as_mut_ptr().cast(), name.len() - 1) };
    let name = CStr::from_bytes_until_nul(&name).ok()?;
    (result == 0).then(|| name.to_string_lossy().into_owned())
}
