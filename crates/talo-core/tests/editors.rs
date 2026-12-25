//! S11: the programs that open a folder, with fake ones, and the name of the computer. One test for all
//! that reads the `PATH`, which is of the whole process.

use std::collections::HashSet;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use talo_core::editors::{self, KNOWN, Kind};
use tempfile::tempdir;

fn names(found: &[editors::Installed]) -> Vec<&'static str> {
    found.iter().map(|it| it.editor.name).collect()
}

#[test]
fn s11_finds_the_installed_ones_by_their_id_or_in_the_folders_of_programs() {
    let dir = tempdir().unwrap();
    let app = |path: &str| {
        let path = dir.path().join(path);
        fs::create_dir_all(&path).unwrap();
        path
    };
    let odd = app("elsewhere/Code.app");
    let gone = dir.path().join("gone/Cursor.app");
    app("Applications/Zed.app");
    app("Applications/PyCharm CE.app");
    let place = |bundle: &str| match bundle {
        "com.microsoft.VSCode" => Some(odd.clone()),
        "com.todesktop.230313mzl4w4u92" => Some(gone.clone()),
        _ => None,
    };
    let folders = [dir.path().join("nothing"), dir.path().join("Applications")];
    let found = editors::installed(place, &folders);
    assert_eq!(names(&found), ["VS Code", "Zed", "PyCharm"]);
    assert_eq!(found[0].path, odd);
    assert_eq!(found[2].bundle, "com.jetbrains.pycharm.ce");
    assert!(editors::installed(|_| None, &[]).is_empty());
}

#[test]
fn s11_each_known_one_has_a_name_of_its_own() {
    let ids: HashSet<_> = KNOWN.iter().map(|editor| editor.id).collect();
    let names: HashSet<_> = KNOWN.iter().map(|editor| editor.name).collect();
    assert_eq!((ids.len(), names.len()), (KNOWN.len(), KNOWN.len()));
    assert_eq!(KNOWN[0].name, "VS Code");
    assert_eq!(KNOWN.last().unwrap().kind, Kind::Files);
}

#[tokio::test]
async fn s11_opens_a_folder_and_names_the_computer() {
    let dir = tempdir().unwrap();
    let log = dir.path().join("log");
    let program = |name: &str, script: &str| {
        let path: PathBuf = dir.path().join("bin").join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, format!("#!/bin/sh\n{script}\n")).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    };
    program(
        "open",
        &format!(
            "for part in \"$@\"; do echo \"$part\" >> '{}'; done\n\
             [ \"$2\" = none ] && {{ echo 'Unable to find it' >&2; exit 1; }}\nexit 0",
            log.display()
        ),
    );
    program("scutil", "[ \"$*\" = '--get ComputerName' ] && echo \"Ada's Mac\"");
    // SAFETY: nothing else of this binary reads the environment.
    let path = format!("{}:/usr/bin:/bin", dir.path().join("bin").display());
    unsafe { std::env::set_var("PATH", path) };

    let folder = dir.path().join("a folder; $(touch no)");
    fs::create_dir(&folder).unwrap();
    editors::open("dev.zed.Zed", &folder).await.unwrap();
    let said = fs::read_to_string(&log).unwrap();
    assert_eq!(said, format!("-b\ndev.zed.Zed\n{}\n", folder.display()));
    let error = editors::open("none", &folder).await.unwrap_err();
    assert_eq!(error.to_string(), "Unable to find it");

    fs::remove_file(&log).unwrap();
    for gone in [dir.path().join("gone").as_path(), Path::new("relative")] {
        let error = editors::open("dev.zed.Zed", gone).await.unwrap_err();
        assert_eq!(error.to_string(), "The repository folder is no longer available.");
    }
    assert!(!log.exists());

    assert_eq!(talo_core::computer::name().await, "Ada's Mac");
    program("scutil", "exit 1");
    let host = talo_core::computer::name().await;
    assert!(!host.is_empty() && !host.ends_with(".local"), "{host}");
}
