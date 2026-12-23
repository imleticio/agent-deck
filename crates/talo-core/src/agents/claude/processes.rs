//! What a stopped `claude` leaves behind (HU #28 CA8): the commands it started, and theirs. They
//! are listed before it is interrupted, because once it ends nothing says they were its own.
//!
//! One whose parents had all ended before that belongs to nobody, and is not found.

use std::collections::HashSet;
use std::process::{Output, Stdio};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use tokio::process::Command;
use tokio::time::timeout;

/// How long `ps` or `kill` may take.
const LIMIT: Duration = Duration::from_secs(2);

/// How many times what is left is looked for: a command may start another one while it is killed.
const ROUNDS: usize = 5;

/// A process and when it started, so another one that gets its number later is not taken for it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct Process {
    pid: u32,
    started: String,
}

struct Listed {
    process: Process,
    parent: u32,
}

/// A process, those it started, and theirs. Its clones are the same tree, so what one of them found
/// is not lost if it is dropped before it kills them all.
#[derive(Clone, Default)]
pub(super) struct Tree(Arc<Mutex<HashSet<Process>>>);

impl Tree {
    /// Adds `root`, which must not have been waited for yet, and everything started since by it
    /// or by the ones already here. Gives the ones that are running.
    pub async fn grow(&self, root: Option<u32>) -> Vec<u32> {
        let mut listed = list().await;
        let mut running = Vec::new();
        let mut tree = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        loop {
            // One round per generation.
            let (family, rest): (Vec<_>, Vec<_>) = listed.into_iter().partition(|one| {
                Some(one.process.pid) == root
                    || tree.contains(&one.process)
                    || running.contains(&one.parent)
            });
            if family.is_empty() {
                return running;
            }
            listed = rest;
            for one in family {
                running.push(one.process.pid);
                tree.insert(one.process);
            }
        }
    }

    /// Kills every one that still runs, and what they start meanwhile.
    pub async fn kill(&self) {
        for _ in 0..ROUNDS {
            let running = self.grow(None).await;
            if running.is_empty() {
                return;
            }
            let pids = running.iter().map(u32::to_string);
            run(Command::new("/bin/kill").arg("-KILL").args(pids)).await;
        }
    }
}

/// The processes of this machine, without those that ended and wait for their parent.
async fn list() -> Vec<Listed> {
    let mut command = Command::new("/bin/ps");
    command
        .env("LC_ALL", "C")
        .args(["-axo", "pid=,ppid=,stat=,lstart="]);
    let output = run(&mut command).await;
    let output = output.map(|output| output.stdout).unwrap_or_default();
    String::from_utf8_lossy(&output)
        .lines()
        .filter_map(|line| {
            let mut fields = line.split_whitespace();
            let pid = fields.next()?.parse().ok()?;
            let parent = fields.next()?.parse().ok()?;
            let state = fields.next()?;
            let started = fields.collect::<Vec<_>>().join(" ");
            (!state.starts_with('Z')).then_some(Listed {
                process: Process { pid, started },
                parent,
            })
        })
        .collect()
}

async fn run(command: &mut Command) -> Option<Output> {
    let output = command
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .output();
    timeout(LIMIT, output).await.ok()?.ok()
}
