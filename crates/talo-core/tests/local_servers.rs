//! The local servers for the browser (S7), as a fake `lsof` in the search path writes them.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use talo_core::local_servers::{LocalServer, local_servers};
use tempfile::tempdir;

fn lsof(folder: &Path, script: &str) {
    let file = folder.join("lsof");
    fs::write(&file, format!("#!/bin/sh\n{script}\n")).unwrap();
    fs::set_permissions(&file, fs::Permissions::from_mode(0o755)).unwrap();
}

/// One test: the search path is the one of the whole process.
#[tokio::test]
async fn s7_the_servers_that_listen_here_by_port_and_once() {
    let folder = tempdir().unwrap();
    // SAFETY: nothing else runs in this process yet.
    unsafe { std::env::set_var("PATH", format!("{}:/usr/bin:/bin", folder.path().display())) };
    let asked = folder.path().join("asked");
    let listing = r"p10
cnode
f21
n*:5173
f22
n[::1]:5173
f23
n127.0.0.1:3000
p11
cCode\x20Helper
f3
n127.0.0.1:8080
p12
crapportd
f4
n*:50123
p13
cpostgres
f5
n127.0.0.1:7777
p14
ccom.docker.backend
f6
n*:5432
f7
n192.168.1.20:9000
f8
n0.0.0.0:8081
p15
cruby
f9
n*:3000
nnonsense
";
    lsof(
        folder.path(),
        &format!("echo \"$@\" > '{}'\ncat <<'END'\n{listing}END", asked.display()),
    );
    let server = |port, program: &str| LocalServer { port, program: program.into() };
    assert_eq!(
        local_servers().await.unwrap(),
        [
            server(3000, "node"),
            server(5173, "node"),
            server(8080, "Code Helper"),
            server(8081, "com.docker.backend"),
        ]
    );
    let asked = fs::read_to_string(asked).unwrap();
    assert!(asked.contains("-sTCP:LISTEN") && asked.contains("-a -u"), "{asked}");

    // Nothing listens: it fails, without a reason.
    lsof(folder.path(), "exit 1");
    assert_eq!(local_servers().await.unwrap(), []);

    lsof(folder.path(), "echo 'no permission' >&2; exit 1");
    let error = local_servers().await.unwrap_err().to_string();
    assert!(error.contains("no permission"), "{error}");
}
