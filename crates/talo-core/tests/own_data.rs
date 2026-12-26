//! HU #29: agent-deck's own data folder, its lock and the first copy of Talo's data (CA1–CA5,
//! CA8). Both folders are always temporary ones.

use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use rusqlite::Connection;
use talo_core::Core;
use talo_core::data_dir::{FolderLock, copy_from_talo};
use talo_core::models::{MessageRole, MessageStatus};
use tempfile::{TempDir, tempdir};

/// Talo's folder with a project, two chats, three messages and a session, and agent-deck's folder,
/// not created yet.
struct Folders {
    _root: TempDir,
    talo: PathBuf,
    own: PathBuf,
}

const IMAGE: &[u8] = b"\x89PNG\r\n\x1a\nhaze";

/// Leaves the database of `talo` as Talo writes it: its schema stops at version 5.
fn as_talo(talo: &Path) {
    Connection::open(talo.join("talo.db"))
        .unwrap()
        .execute_batch(
            "DROP INDEX conversations_side_of;
             ALTER TABLE conversations DROP COLUMN side_of;
             ALTER TABLE conversations DROP COLUMN terminal_agent;
             ALTER TABLE conversations DROP COLUMN terminal_end;
             DROP TABLE thread_links;
             DROP TABLE project_scripts;
             ALTER TABLE conversations DROP COLUMN seen_sequence;
             ALTER TABLE conversations DROP COLUMN pinned_at;
             ALTER TABLE conversations DROP COLUMN settled_at;
             ALTER TABLE conversations DROP COLUMN chosen_provider_id;
             ALTER TABLE conversations DROP COLUMN chosen_model_id;
             ALTER TABLE conversations DROP COLUMN chosen_effort;
             ALTER TABLE conversations DROP COLUMN permission_level;
             ALTER TABLE messages DROP COLUMN model_id;
             DROP INDEX projects_root_path;
             ALTER TABLE projects DROP COLUMN root_path;
             DROP TABLE turn_requests;
             DROP TABLE turn_items;
             DROP TABLE turns;
             PRAGMA user_version = 5;",
        )
        .unwrap();
}

async fn folders() -> Folders {
    let root = tempdir().unwrap();
    let talo = root.path().join("app.talo.desktop");
    let own = root.path().join("agent-deck");
    let core = Core::initialize(talo.clone()).unwrap();
    let project = core.create_project("Api".into(), None).await.unwrap();
    let chat = core
        .create_conversation(Some(project.id), "Fix the login".into(), None)
        .await
        .unwrap();
    core.create_conversation(None, "Loose chat".into(), None)
        .await
        .unwrap();
    for (role, content) in [
        (MessageRole::User, "hello"),
        (MessageRole::Assistant, "hi"),
        (MessageRole::User, "bye"),
    ] {
        core.create_message(
            chat.id.clone(),
            role,
            content.into(),
            MessageStatus::Completed,
        )
        .await
        .unwrap();
    }
    core.database()
        .link_session(&chat.id, "claude", "session-1")
        .unwrap();
    drop(core);
    as_talo(&talo);
    fs::create_dir(talo.join("backgrounds")).unwrap();
    fs::write(talo.join("backgrounds/haze-1-2.png"), IMAGE).unwrap();
    fs::write(talo.join("preferences.json"), preferences(&talo)).unwrap();
    Folders {
        _root: root,
        talo,
        own,
    }
}

/// The issue's `preferences.json`, with the image in `folder`.
fn preferences(folder: &Path) -> String {
    with_image(&folder.join("backgrounds/haze-1-2.png").to_string_lossy())
}

fn with_image(path: &str) -> String {
    format!(r#"{{"imagePath":"{path}","scope":"all","emptyOpacity":24,"sessionOpacity":14}}"#)
}

fn copy(folders: &Folders) -> Result<bool, String> {
    let lock = FolderLock::acquire(&folders.own).unwrap().expect("free");
    copy_from_talo(&folders.talo, &lock).map_err(|error| error.to_string())
}

async fn titles(folder: &Path) -> Vec<String> {
    let core = Core::initialize(folder.to_owned()).unwrap();
    let mut titles = Vec::new();
    for project in core.list_projects().await.unwrap() {
        for chat in core.list_conversations(Some(project.id)).await.unwrap() {
            titles.push(format!("{}/{}", project.name, chat.title));
        }
    }
    for chat in core.list_conversations(None).await.unwrap() {
        if chat.project_id.is_none() {
            titles.push(chat.title);
        }
    }
    titles
}

/// Every file of `folder` with its bytes, but SQLite's shared memory.
fn bytes(folder: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut files = BTreeMap::new();
    for entry in fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            files.extend(bytes(&path));
        } else if path
            .extension()
            .is_none_or(|extension| extension != "db-shm")
        {
            files.insert(path.clone(), fs::read(&path).unwrap());
        }
    }
    files
}

/// What is left in agent-deck's folder, but the lock.
fn left(folders: &Folders) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(&folders.own)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .filter(|name| name != "app.lock")
        .collect();
    names.sort();
    names
}

fn assert_nothing_copied(folders: &Folders) {
    assert_eq!(left(folders), Vec::<String>::new());
}

#[tokio::test]
async fn ca1_copies_projects_chats_messages_sessions_preferences_and_images() {
    let folders = folders().await;

    assert_eq!(copy(&folders), Ok(true));

    assert_eq!(
        titles(&folders.own).await,
        ["Api/Fix the login", "Loose chat"]
    );
    let connection = Connection::open(folders.own.join("talo.db")).unwrap();
    let session: String = connection
        .query_row("SELECT external_id FROM external_sessions", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(session, "session-1");
    let messages: u32 = connection
        .query_row("SELECT count(*) FROM messages", [], |row| row.get(0))
        .unwrap();
    assert_eq!(messages, 3);
    drop(connection);
    assert_eq!(
        fs::read(folders.own.join("backgrounds/haze-1-2.png")).unwrap(),
        IMAGE
    );
    assert_eq!(
        left(&folders),
        ["backgrounds", "preferences.json", "talo.db"]
    );
}

#[tokio::test]
async fn ca1_copies_what_is_only_in_the_wal_with_talo_open() {
    let folders = folders().await;
    // Talo is open: its connection keeps the last change in the `-wal` file.
    let talo = Connection::open(folders.talo.join("talo.db")).unwrap();
    talo.pragma_update(None, "wal_autocheckpoint", 0).unwrap();
    talo.execute(
        "UPDATE conversations SET title = 'Only in the WAL' WHERE project_id IS NULL",
        [],
    )
    .unwrap();
    // And it is in the middle of another write, which does not stop the copy.
    talo.execute_batch("BEGIN IMMEDIATE; UPDATE conversations SET title = 'Not committed'")
        .unwrap();
    assert!(
        fs::metadata(folders.talo.join("talo.db-wal"))
            .unwrap()
            .len()
            > 0
    );

    assert_eq!(copy(&folders), Ok(true));

    assert_eq!(
        titles(&folders.own).await,
        ["Api/Fix the login", "Only in the WAL"]
    );
    talo.execute_batch("COMMIT").unwrap();
}

/// Talo's files as a crash leaves them: the last change only in the `-wal`.
fn crash_with_a_wal(folders: &Folders) {
    let talo = Connection::open(folders.talo.join("talo.db")).unwrap();
    talo.pragma_update(None, "wal_autocheckpoint", 0).unwrap();
    talo.execute(
        "UPDATE conversations SET title = 'Only in the WAL' WHERE project_id IS NULL",
        [],
    )
    .unwrap();
    let files: Vec<_> = ["talo.db", "talo.db-wal"]
        .map(|name| (name, fs::read(folders.talo.join(name)).unwrap()))
        .into();
    drop(talo);
    for (name, content) in files {
        fs::write(folders.talo.join(name), content).unwrap();
    }
}

#[tokio::test]
async fn ca1_and_ca2_copy_the_wal_of_a_closed_talo_and_leave_its_bytes_alone() {
    let folders = folders().await;
    crash_with_a_wal(&folders);
    let before = bytes(&folders.talo);

    assert_eq!(copy(&folders), Ok(true));

    assert_eq!(bytes(&folders.talo), before);
    assert_eq!(
        titles(&folders.own).await,
        ["Api/Fix the login", "Only in the WAL"]
    );
}

#[tokio::test]
async fn ca2_talos_files_keep_their_bytes_and_talo_still_opens_them() {
    let folders = folders().await;
    let before = bytes(&folders.talo);

    assert_eq!(copy(&folders), Ok(true));

    let mut after = bytes(&folders.talo);
    // Reading a WAL database may leave an empty `-wal`.
    if let Some(wal) = after.remove(&folders.talo.join("talo.db-wal")) {
        assert!(wal.is_empty());
    }
    assert_eq!(after, before);
    assert_eq!(
        titles(&folders.talo).await,
        ["Api/Fix the login", "Loose chat"]
    );
}

#[tokio::test]
async fn ca3_the_image_path_points_at_the_copied_file() {
    let folders = folders().await;

    assert_eq!(copy(&folders), Ok(true));

    // The issue's example: only the folder changes, the rest of the file stays as it was.
    assert_eq!(
        fs::read_to_string(folders.own.join("preferences.json")).unwrap(),
        preferences(&folders.own)
    );
}

#[tokio::test]
async fn ca3_an_image_path_outside_talos_backgrounds_stays() {
    for path in [
        "/Users/me/Pictures/haze.png".to_owned(),
        "TALO/backgrounds-old/haze.png".to_owned(),
        "TALO/backgrounds/../haze.png".to_owned(),
        "TALO/haze.png".to_owned(),
    ] {
        let folders = folders().await;
        let stored = with_image(&path.replace("TALO", &folders.talo.to_string_lossy()));
        fs::write(folders.talo.join("preferences.json"), &stored).unwrap();

        assert_eq!(copy(&folders), Ok(true));

        let copied = fs::read_to_string(folders.own.join("preferences.json")).unwrap();
        assert_eq!(copied, stored);
    }
}

#[tokio::test]
async fn ca3_an_escaped_image_path_is_rewritten_too() {
    let folders = folders().await;
    let stored = preferences(&folders.talo).replace('/', "\\/");
    fs::write(folders.talo.join("preferences.json"), stored).unwrap();

    assert_eq!(copy(&folders), Ok(true));

    let copied = fs::read(folders.own.join("preferences.json")).unwrap();
    let copied: serde_json::Value = serde_json::from_slice(&copied).unwrap();
    assert_eq!(
        copied["imagePath"].as_str().map(Path::new),
        Some(folders.own.join("backgrounds/haze-1-2.png").as_path())
    );
    assert_eq!(copied["emptyOpacity"], 24);
}

#[tokio::test]
async fn ca1_preferences_talo_could_not_read_either_and_missing_ones_do_not_stop_the_copy() {
    let broken = folders().await;
    fs::write(broken.talo.join("preferences.json"), "{half").unwrap();
    assert_eq!(copy(&broken), Ok(true));
    assert_eq!(
        fs::read(broken.own.join("preferences.json")).unwrap(),
        b"{half"
    );

    let bare = folders().await;
    fs::remove_file(bare.talo.join("preferences.json")).unwrap();
    fs::remove_dir_all(bare.talo.join("backgrounds")).unwrap();
    assert_eq!(copy(&bare), Ok(true));
    assert_eq!(left(&bare), ["talo.db"]);
}

#[tokio::test]
async fn ca4_a_folder_with_its_database_is_never_copied_to_again() {
    let folders = folders().await;
    assert_eq!(copy(&folders), Ok(true));
    let talo = Core::initialize(folders.talo.clone()).unwrap();
    talo.create_conversation(None, "New in Talo".into(), None)
        .await
        .unwrap();
    let own = Core::initialize(folders.own.clone()).unwrap();
    own.create_conversation(None, "New in agent-deck".into(), None)
        .await
        .unwrap();

    assert_eq!(copy(&folders), Ok(false));

    let (own, talo) = (titles(&folders.own).await, titles(&folders.talo).await);
    assert!(
        !own.contains(&"New in Talo".to_owned()) && own.len() == 3,
        "{own:?}"
    );
    assert!(
        !talo.contains(&"New in agent-deck".to_owned()) && talo.len() == 3,
        "{talo:?}"
    );
}

#[test]
fn ca4_without_talo_there_is_nothing_to_copy() {
    let root = tempdir().unwrap();
    let own = root.path().join("agent-deck");
    let lock = FolderLock::acquire(&own).unwrap().unwrap();
    // Neither a missing folder nor one without a database.
    let talo = root.path().join("app.talo.desktop");
    assert!(!copy_from_talo(&talo, &lock).unwrap());
    fs::create_dir(&talo).unwrap();
    assert!(!copy_from_talo(&talo, &lock).unwrap());
    assert_eq!(fs::read_dir(&talo).unwrap().count(), 0);
    assert!(!own.join("talo.db").exists());
}

#[tokio::test]
async fn ca5_a_copy_cut_by_a_dead_process_starts_again_from_scratch() {
    let folders = folders().await;
    // What a process that died in the middle left: half of each thing.
    assert_eq!(copy(&folders), Ok(true));
    let staging = folders.own.join("talo-copy.tmp");
    fs::create_dir_all(staging.join("backgrounds")).unwrap();
    fs::rename(folders.own.join("talo.db"), staging.join("talo.db")).unwrap();
    let half = fs::read(staging.join("talo.db")).unwrap();
    fs::write(staging.join("talo.db"), &half[..half.len() / 2]).unwrap();
    fs::write(staging.join("talo.db-journal"), "half").unwrap();
    fs::write(staging.join("backgrounds/haze-9-9.png"), "half").unwrap();
    fs::write(folders.own.join("preferences.json"), "half").unwrap();
    // A stale `-wal` would be replayed over the new database.
    crash_with_a_wal(&folders);
    fs::copy(
        folders.talo.join("talo.db-wal"),
        folders.own.join("talo.db-wal"),
    )
    .unwrap();
    fs::remove_file(folders.talo.join("talo.db-wal")).unwrap();

    assert_eq!(copy(&folders), Ok(true));

    assert_eq!(
        left(&folders),
        ["backgrounds", "preferences.json", "talo.db"]
    );
    assert_eq!(
        titles(&folders.own).await,
        ["Api/Fix the login", "Loose chat"]
    );
    assert_eq!(
        fs::read_to_string(folders.own.join("preferences.json")).unwrap(),
        preferences(&folders.own)
    );
    assert!(!folders.own.join("backgrounds/haze-9-9.png").exists());
}

/// Each step's failure: the copy says why, leaves nothing behind, and works once it is fixed.
#[tokio::test]
async fn ca5_a_failure_at_any_step_leaves_nothing_and_can_be_retried() {
    type Step = fn(&Folders);
    let cases: [(&str, Step, Step); 7] = [
        (
            "talo.db",
            |f| {
                fs::rename(f.talo.join("talo.db"), f.talo.join("saved")).unwrap();
                fs::write(
                    f.talo.join("talo.db"),
                    "not a database, only some text".repeat(99),
                )
                .unwrap();
            },
            |f| fs::rename(f.talo.join("saved"), f.talo.join("talo.db")).unwrap(),
        ),
        (
            "talo.db",
            |f| {
                let db = f.talo.join("talo.db");
                fs::copy(&db, f.talo.join("saved")).unwrap();
                // A valid header over broken pages.
                let mut content = fs::read(&db).unwrap();
                let page = 4096.min(content.len() / 2);
                content[page..].fill(0x5a);
                fs::write(&db, content).unwrap();
            },
            |f| fs::rename(f.talo.join("saved"), f.talo.join("talo.db")).unwrap(),
        ),
        (
            "preferences.json",
            |f| {
                fs::remove_file(f.talo.join("preferences.json")).unwrap();
                fs::create_dir(f.talo.join("preferences.json")).unwrap();
            },
            |f| {
                fs::remove_dir(f.talo.join("preferences.json")).unwrap();
                fs::write(f.talo.join("preferences.json"), "{}").unwrap();
            },
        ),
        (
            "haze-1-2.png",
            |f| mode(&f.talo.join("backgrounds/haze-1-2.png"), 0o000),
            |f| mode(&f.talo.join("backgrounds/haze-1-2.png"), 0o644),
        ),
        // Moving into place: images, then preferences, then the database.
        (
            "backgrounds",
            |f| fs::write(f.own.join("backgrounds"), "a file").unwrap(),
            |f| fs::remove_file(f.own.join("backgrounds")).unwrap(),
        ),
        (
            "preferences.json",
            |f| fs::create_dir(f.own.join("preferences.json")).unwrap(),
            |f| fs::remove_dir(f.own.join("preferences.json")).unwrap(),
        ),
        (
            "talo.db",
            |f| fs::create_dir(f.own.join("talo.db-wal")).unwrap(),
            |f| fs::remove_dir(f.own.join("talo.db-wal")).unwrap(),
        ),
    ];
    for (index, (name, fail, repair)) in cases.into_iter().enumerate() {
        let folders = folders().await;
        fs::create_dir(&folders.own).unwrap();
        fail(&folders);
        let before = left(&folders);

        let error = copy(&folders).expect_err("the copy fails");

        assert!(
            error.starts_with(&format!("{name}: ")),
            "case {index}: {error}"
        );
        assert_eq!(left(&folders), before, "case {index}");
        repair(&folders);
        assert_eq!(copy(&folders), Ok(true), "case {index}");
        assert_eq!(
            titles(&folders.own).await,
            ["Api/Fix the login", "Loose chat"],
            "case {index}"
        );
    }
}

fn mode(path: &Path, mode: u32) {
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
}

#[tokio::test]
async fn ca5_a_locked_talo_database_fails_instead_of_waiting_forever() {
    let folders = folders().await;
    let talo = Connection::open(folders.talo.join("talo.db")).unwrap();
    talo.pragma_update(None, "locking_mode", "EXCLUSIVE")
        .unwrap();
    talo.execute_batch("BEGIN EXCLUSIVE").unwrap();

    let error = copy(&folders).unwrap_err();

    assert_eq!(error, "talo.db: database is locked");
    assert_nothing_copied(&folders);
}

#[tokio::test]
async fn ca5_a_talo_newer_than_this_app_is_not_copied() {
    let folders = folders().await;
    // From 6 on they are agent-deck's own versions: in Talo they would be other changes.
    for version in [6, 7, 999] {
        Connection::open(folders.talo.join("talo.db"))
            .unwrap()
            .pragma_update(None, "user_version", version)
            .unwrap();

        assert_eq!(
            copy(&folders).unwrap_err(),
            format!("talo.db: Database schema version {version} is newer than this application")
        );
        assert_nothing_copied(&folders);
    }
}

#[test]
fn ca8_a_folder_has_one_lock_and_two_folders_have_two() {
    let root = tempdir().unwrap();
    let (one, other) = (root.path().join("one"), root.path().join("other"));

    let first = FolderLock::acquire(&one)
        .unwrap()
        .expect("a new folder is free");
    assert_eq!(first.directory(), one);
    assert!(FolderLock::acquire(&one).unwrap().is_none());
    assert!(FolderLock::acquire(&other).unwrap().is_some());

    drop(first);
    assert!(FolderLock::acquire(&one).unwrap().is_some());
}

#[test]
fn ca8_a_folder_that_cannot_be_created_is_an_error_not_a_running_app() {
    let root = tempdir().unwrap();
    let file = root.path().join("file");
    fs::write(&file, "not a folder").unwrap();
    assert!(FolderLock::acquire(&file).is_err());
}
