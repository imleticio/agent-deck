//! The data directory (HU #29): agent-deck's own folder, the lock that keeps a second process out
//! of it, and the copy of Talo's data that its first start makes.
//!
//! The copy only reads Talo's folder. It gathers everything in a temporary folder inside
//! agent-deck's, then moves it into place with the database last: `talo.db` is there only once the
//! copy is complete, so a copy that failed or was cut starts again from scratch.

use std::ffi::OsString;
use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::time::Duration;

use rusqlite::backup::{Backup, StepResult};
use rusqlite::config::DbConfig;
use rusqlite::{Connection, OpenFlags};
use serde_json::Value;

use crate::database;
use crate::errors::{AppError, AppResult};

/// agent-deck's folder in the user data directory.
const FOLDER: &str = "agent-deck";
/// The original Talo's, which is only read.
const TALO_FOLDER: &str = "app.talo.desktop";
/// The last schema the two apps share. A later one in Talo is not agent-deck's of that number.
const TALO_SCHEMA: u32 = 5;

const LOCK: &str = "app.lock";
const PREFERENCES: &str = "preferences.json";
const BACKGROUNDS: &str = "backgrounds";
/// Where a copy is gathered. It exists only while one runs, or after one was cut.
const STAGING: &str = "talo-copy.tmp";

/// What SQLite keeps next to a database.
const SIDE_FILES: [&str; 3] = ["-journal", "-wal", "-shm"];

/// How long the copy waits for a database that Talo has locked.
const BUSY_TIMEOUT: Duration = Duration::from_secs(5);

/// Default data directory: `dirs::data_dir()/agent-deck`.
///
/// Returns `None` when the platform has no user data directory.
pub fn default_data_dir() -> Option<PathBuf> {
    dirs::data_dir().map(|directory| directory.join(FOLDER))
}

/// The original Talo's data directory: `dirs::data_dir()/app.talo.desktop`.
pub fn talo_data_dir() -> Option<PathBuf> {
    dirs::data_dir().map(|directory| directory.join(TALO_FOLDER))
}

/// The right to use a data directory, for one process at a time: opening the database marks every
/// streaming reply as interrupted, so a second process would cut the first one's. The system
/// releases it when the process ends, however it ends.
#[derive(Debug)]
pub struct FolderLock {
    directory: PathBuf,
    /// Locked while it is open.
    _file: File,
}

impl FolderLock {
    /// Locks `directory`, creating it if needed; `None` when another process has it.
    pub fn acquire(directory: &Path) -> AppResult<Option<Self>> {
        fs::create_dir_all(directory).map_err(storage)?;
        let file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(directory.join(LOCK))
            .map_err(storage)?;
        match file.try_lock() {
            Ok(()) => Ok(Some(Self {
                directory: directory.to_owned(),
                _file: file,
            })),
            Err(TryLockError::WouldBlock) => Ok(None),
            Err(TryLockError::Error(error)) => Err(storage(error)),
        }
    }

    pub fn directory(&self) -> &Path {
        &self.directory
    }
}

/// Copies the database, the preferences and the background images of the `talo` folder into the
/// locked one. Returns `false`, without copying, when the locked folder already has a database or
/// `talo` has none. On an error nothing copied is left. Blocking.
pub fn copy_from_talo(talo: &Path, lock: &FolderLock) -> AppResult<bool> {
    let own = lock.directory();
    let exists = |folder: &Path| {
        folder
            .join(database::FILE)
            .try_exists()
            .map_err(|error| failed(database::FILE, error))
    };
    if exists(own)? || !exists(talo)? {
        return Ok(false);
    }
    let staging = own.join(STAGING);
    let copied = remove_dir(&staging)
        .and_then(|()| gather(talo, own, &staging))
        .and_then(|()| move_into_place(&staging, own));
    // What stays of it is removed by the next copy.
    let removed = remove_dir(&staging);
    copied?;
    if let Err(error) = removed {
        eprintln!("{error}");
    }
    Ok(true)
}

/// Copies `talo` to `staging`, with the preferences as they must be in `own`.
fn gather(talo: &Path, own: &Path, staging: &Path) -> AppResult<()> {
    fs::create_dir(staging).map_err(|error| failed(STAGING, error))?;
    copy_images(&talo.join(BACKGROUNDS), &staging.join(BACKGROUNDS))?;
    match fs::read(talo.join(PREFERENCES)) {
        Ok(stored) => fs::write(
            staging.join(PREFERENCES),
            relocate_image(stored, &talo.join(BACKGROUNDS), &own.join(BACKGROUNDS)),
        )
        .map_err(|error| failed(PREFERENCES, error))?,
        Err(error) if error.kind() == ErrorKind::NotFound => {}
        Err(error) => return Err(failed(PREFERENCES, error)),
    }
    copy_database(&talo.join(database::FILE), &staging.join(database::FILE))
        .map_err(|error| failed(database::FILE, error))
}

/// Moves the gathered copy to `own`, the database last. On an error, what was moved is removed.
fn move_into_place(staging: &Path, own: &Path) -> AppResult<()> {
    let mut moved = Vec::new();
    let result = move_all(staging, own, &mut moved);
    if result.is_err() {
        // The last first: without the database the rest does not count as a copy.
        for path in moved.iter().rev() {
            let _ = if path.is_dir() {
                fs::remove_dir(path)
            } else {
                fs::remove_file(path)
            };
        }
    }
    result
}

/// [`move_into_place`]'s steps; `moved` gets each path they create in `own`, in order.
fn move_all(staging: &Path, own: &Path, moved: &mut Vec<PathBuf>) -> AppResult<()> {
    move_images(&staging.join(BACKGROUNDS), &own.join(BACKGROUNDS), moved)
        .map_err(|error| failed(BACKGROUNDS, error))?;
    let preferences = staging.join(PREFERENCES);
    if preferences.exists() {
        rename(&preferences, own.join(PREFERENCES), moved)
            .map_err(|error| failed(PREFERENCES, error))?;
    }
    move_database(staging, own, moved).map_err(|error| failed(database::FILE, error))
}

fn move_images(from: &Path, to: &Path, moved: &mut Vec<PathBuf>) -> io::Result<()> {
    let images = files(from)?;
    if images.is_empty() {
        return Ok(());
    }
    if !to.is_dir() {
        fs::create_dir(to)?;
        moved.push(to.to_owned());
    }
    for (name, image) in images {
        rename(&image, to.join(name), moved)?;
    }
    File::open(to)?.sync_all()
}

fn move_database(staging: &Path, own: &Path, moved: &mut Vec<PathBuf>) -> io::Result<()> {
    // Left by a database that is gone: SQLite would replay them over the new one.
    for suffix in SIDE_FILES {
        match fs::remove_file(own.join(format!("{}{suffix}", database::FILE))) {
            Err(error) if error.kind() != ErrorKind::NotFound => return Err(error),
            _ => {}
        }
    }
    // The preferences' and the images' names, before the one that says that the copy is complete.
    File::open(own)?.sync_all()?;
    rename(&staging.join(database::FILE), own.join(database::FILE), moved)?;
    File::open(own)?.sync_all()
}

/// Moves a copied file once its content is on the disk: after a power cut nothing in place is cut.
fn rename(from: &Path, to: PathBuf, moved: &mut Vec<PathBuf>) -> io::Result<()> {
    File::open(from)?.sync_all()?;
    fs::rename(from, &to)?;
    moved.push(to);
    Ok(())
}

fn copy_images(from: &Path, to: &Path) -> AppResult<()> {
    let images = files(from).map_err(|error| failed(BACKGROUNDS, error))?;
    if images.is_empty() {
        return Ok(());
    }
    fs::create_dir(to).map_err(|error| failed(BACKGROUNDS, error))?;
    for (name, image) in images {
        fs::copy(&image, to.join(&name)).map_err(|error| failed(&name.to_string_lossy(), error))?;
    }
    Ok(())
}

/// The files directly in `directory` (Talo makes no folders in `backgrounds`) with their names;
/// none if it does not exist.
fn files(directory: &Path) -> io::Result<Vec<(OsString, PathBuf)>> {
    let entries = match fs::read_dir(directory) {
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        entries => entries?,
    };
    let mut files = Vec::new();
    for entry in entries {
        let entry = entry?;
        if entry.path().is_file() {
            files.push((entry.file_name(), entry.path()));
        }
    }
    Ok(files)
}

/// Copies the database at `from`, opened read-only, to the new file `to`: a snapshot with what is
/// only in the `-wal` yet, also while Talo writes. The copy is checked before it is accepted.
fn copy_database(from: &Path, to: &Path) -> AppResult<()> {
    let source = Connection::open_with_flags(
        from,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(storage)?;
    // Closing it must not move the `-wal` into Talo's file.
    source
        .set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)
        .map_err(storage)?;
    source.busy_timeout(BUSY_TIMEOUT).map_err(storage)?;
    let mut copy = Connection::open(to).map_err(storage)?;
    let step = Backup::new(&source, &mut copy)
        .and_then(|backup| backup.step(-1))
        .map_err(storage)?;
    // One step takes every page, unless Talo has the database locked.
    if step != StepResult::Done {
        return Err(storage("database is locked"));
    }
    let version: u32 = copy
        .pragma_query_value(None, "user_version", |row| row.get(0))
        .map_err(storage)?;
    if version > TALO_SCHEMA {
        return Err(database::unsupported_schema(version));
    }
    // The backup copies damaged pages as they are.
    let check: String = copy
        .query_row("PRAGMA quick_check(1)", [], |row| row.get(0))
        .map_err(storage)?;
    if check != "ok" {
        return Err(storage(check));
    }
    copy.close().map_err(|(_, error)| storage(error))
}

/// The stored preferences with an `imagePath` in Talo's `from` folder pointing at the same file in
/// `to`. Everything else stays as it was, also a file that is not valid JSON (the app reads it as
/// the defaults).
fn relocate_image(stored: Vec<u8>, from: &Path, to: &Path) -> Vec<u8> {
    let Ok(Value::Object(mut preferences)) = serde_json::from_slice(&stored) else {
        return stored;
    };
    let Some(name) = preferences
        .get("imagePath")
        .and_then(Value::as_str)
        .map(Path::new)
        .filter(|path| path.parent() == Some(from))
        .and_then(Path::file_name)
    else {
        return stored;
    };
    let old = Value::from(from.join(name).to_string_lossy()).to_string();
    let new = Value::from(to.join(name).to_string_lossy());
    let text = String::from_utf8_lossy(&stored);
    if text.contains(&old) {
        return text.replacen(&old, &new.to_string(), 1).into_bytes();
    }
    // Written with other escapes: only the value matters.
    preferences.insert("imagePath".into(), new);
    Value::Object(preferences).to_string().into_bytes()
}

fn remove_dir(directory: &Path) -> AppResult<()> {
    match fs::remove_dir_all(directory) {
        Err(error) if error.kind() != ErrorKind::NotFound => Err(failed(STAGING, error)),
        _ => Ok(()),
    }
}

fn storage(error: impl ToString) -> AppError {
    AppError::new("storage", error.to_string())
}

/// `error`, saying which file it is about.
fn failed(file: &str, error: impl std::fmt::Display) -> AppError {
    AppError::new("talo_copy", format!("{file}: {error}"))
}
