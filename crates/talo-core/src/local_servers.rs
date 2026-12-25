//! The servers of this user that listen on this computer, as the ones of the projects that are being
//! made. They are only listed: nothing connects to them.

use std::collections::BTreeMap;
use std::process::Stdio;
use std::time::Duration;

use crate::errors::{AppError, AppResult};
use crate::search_path;

const LIMIT: Duration = Duration::from_secs(10);

/// The ports of databases and of other servers that a browser cannot show.
const NOT_WEB: [u16; 22] = [
    22, 25, 53, 88, 111, 445, 548, 1433, 1521, 2375, 3283, 3306, 4222, 5432, 5433, 5672, 5900, 6379, 9042,
    11211, 27017, 33060,
];

/// The programs of macOS that always listen, databases, and Talo itself.
const NOT_SERVERS: [&str; 14] = [
    "rapportd",
    "ControlCenter",
    "ControlCe",
    "sharingd",
    "identityservicesd",
    "remoted",
    "launchd",
    "postgres",
    "mysqld",
    "mariadbd",
    "mongod",
    "redis-server",
    "agent-deck",
    "Talo",
];

/// A port that a program listens on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalServer {
    pub port: u16,
    /// The name of the program, as `node`.
    pub program: String,
}

/// The servers of this user that a browser may open, by port.
pub async fn local_servers() -> AppResult<Vec<LocalServer>> {
    let failed = |reason: String| AppError::new("local_servers", reason);
    // SAFETY: a plain call that always works.
    let user = unsafe { libc::getuid() }.to_string();
    let mut command = search_path::system_command("lsof").await;
    command
        // -a: of this user and also listening. +c0: the whole name of the program.
        .args(["-nPw", "+c0", "-a", "-u", &user, "-iTCP", "-sTCP:LISTEN", "-Fpcn"])
        .stdin(Stdio::null())
        .kill_on_drop(true);
    let output = tokio::time::timeout(LIMIT, command.output())
        .await
        .map_err(|_| failed("The list of local servers took too long.".into()))?
        .map_err(|error| failed(format!("The local servers could not be read: {error}")))?;
    let error = String::from_utf8_lossy(&output.stderr);
    // It also fails when nothing listens, without a word.
    if !output.status.success() && output.stdout.is_empty() && !error.trim().is_empty() {
        return Err(failed(format!("The local servers could not be read: {}", error.trim())));
    }
    Ok(servers(&String::from_utf8_lossy(&output.stdout), std::process::id()))
}

/// The servers in what `lsof -Fpcn` writes: a line for the process, one for its program, and one for each
/// address it listens on. Those of the process `own` are not there.
fn servers(output: &str, own: u32) -> Vec<LocalServer> {
    let mut found = BTreeMap::new();
    let (mut process, mut program) = (None, String::new());
    for line in output.lines() {
        let Some((field, value)) = line.split_at_checked(1) else {
            continue;
        };
        match field {
            "p" => (process, program) = (value.parse::<u32>().ok(), String::new()),
            "c" => program = unescaped(value),
            "n" if process != Some(own) && !NOT_SERVERS.contains(&program.as_str()) => {
                if let Some(port) = port(value).filter(|port| !NOT_WEB.contains(port)) {
                    found.entry(port).or_insert_with(|| program.clone());
                }
            }
            _ => {}
        }
    }
    let servers = found.into_iter();
    servers.map(|(port, program)| LocalServer { port, program }).collect()
}

/// The port of an address that this computer reaches as `localhost`.
fn port(address: &str) -> Option<u16> {
    let (host, port) = address.rsplit_once(':')?;
    let here = matches!(host, "*" | "0.0.0.0" | "[::]" | "[::1]" | "localhost") || host.starts_with("127.");
    port.parse().ok().filter(|port| here && *port > 0)
}

/// `lsof` writes the spaces of a name as `\x20`.
fn unescaped(name: &str) -> String {
    let mut parts = name.split("\\x");
    let mut whole = parts.next().unwrap_or_default().as_bytes().to_vec();
    for part in parts {
        let byte = part.get(..2).and_then(|code| u8::from_str_radix(code, 16).ok());
        match byte {
            Some(byte) => {
                whole.push(byte);
                whole.extend(&part.as_bytes()[2..]);
            }
            None => {
                whole.extend(b"\\x");
                whole.extend(part.as_bytes());
            }
        }
    }
    String::from_utf8_lossy(&whole).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn s7_talo_itself_is_not_one_of_the_servers() {
        let output = "p12\ncnode\nf20\nn*:3000\np34\ncnode\nf3\nn*:4000\n";
        let ports = |own| servers(output, own).iter().map(|server| server.port).collect::<Vec<_>>();
        assert_eq!(ports(1), [3000, 4000]);
        assert_eq!(ports(34), [3000]);
    }
}
