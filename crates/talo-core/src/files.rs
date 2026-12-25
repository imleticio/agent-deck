//! The files of a folder, for who wants to look at them or change one: their list and what is in one of
//! them. Neither reading nor writing one leaves the folder, nor waits for something that is not a file.

use std::collections::{HashSet, VecDeque};
use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, Instant};

use crate::errors::{AppError, AppResult};
use crate::search_path;
use crate::worktrees::{LIMIT, NOT_A_REPOSITORY, git_bytes};

/// The error kind of a folder that is not there any more.
pub const FOLDER_GONE: &str = "folder_gone";

/// The most files of a folder that are listed.
pub const MAX_FILES: usize = 100_000;

/// The biggest file that is read: 1 MB.
pub const MAX_SIZE: u64 = 1024 * 1024;

/// How long a folder outside git is walked: it may be a whole disk.
const WALK: Duration = Duration::from_secs(10);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listing {
    /// Their paths from the folder, with `/`, sorted by their bytes.
    pub files: Vec<String>,
    /// There are more.
    pub cut: bool,
}

/// What is in a file, or why it is not told.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Content {
    Text(String),
    Binary,
    TooLarge,
    /// It is not there any more.
    Gone,
    NoPermission,
    /// It is a link to something out of the folder.
    Outside,
    /// A folder, a pipe, a device.
    NotAFile,
}

/// The files of `folder`: in a repository, those tracked and the new ones that are not ignored; in any
/// other folder, all of them.
pub async fn list(folder: &Path) -> AppResult<Listing> {
    list_at_most(folder, MAX_FILES).await
}

/// [`list`] with another limit.
pub async fn list_at_most(folder: &Path, most: usize) -> AppResult<Listing> {
    let place = folder.to_owned();
    if !blocking(move || Ok(place.is_dir())).await? {
        return Err(folder_gone());
    }
    let mut files = match listed_by_git(folder.to_owned(), most).await {
        Ok(files) => files,
        Err(error) if error.kind == NOT_A_REPOSITORY => {
            let folder = folder.to_owned();
            return blocking(move || Ok(walk(&folder, most, WALK))).await;
        }
        Err(error) => return Err(error),
    };
    files.sort_unstable();
    // One in conflict comes several times.
    files.dedup();
    let cut = files.len() > most;
    files.truncate(most);
    Ok(Listing { files, cut })
}

async fn listed_by_git(folder: PathBuf, most: usize) -> AppResult<Vec<String>> {
    let tracked = git_bytes(&folder, &["ls-files", "-z", "-t", "--stage"], LIMIT).await?;
    let new = git_bytes(&folder, &["ls-files", "-z", "--others", "--exclude-standard"], LIMIT).await?;
    let deleted = git_bytes(&folder, &["ls-files", "-z", "--deleted"], LIMIT).await?;
    let place = folder.clone();
    let (mut files, repositories) = blocking(move || {
        let deleted: HashSet<_> = names(&deleted).collect();
        let (mut files, mut repositories) = (Vec::new(), Vec::new());
        for entry in names(&tracked) {
            let Some((about, path)) = entry.split_once('\t') else {
                continue;
            };
            // A submodule whose data is broken: git answered about the repository around it.
            if deleted.contains(path) || path == "./" {
                continue;
            }
            if about.contains(" 160000 ") {
                // A submodule: without its own data, git would answer about the folder around it.
                if place.join(path).join(".git").exists() {
                    repositories.push(path.to_owned());
                }
            } else if !about.starts_with('S') || place.join(path).symlink_metadata().is_ok() {
                // `S`: left out by `git sparse-checkout`.
                files.push(path.to_owned());
            }
        }
        for path in names(&new) {
            match path.strip_suffix('/') {
                None => files.push(path.to_owned()),
                // Another repository. The worktrees of this one have the same files again.
                Some(path) if place.join(path).join(".git").is_dir() => {
                    repositories.push(path.to_owned());
                }
                Some(_) => {}
            }
        }
        Ok((files, repositories))
    })
    .await?;
    for path in repositories {
        if files.len() > most {
            break;
        }
        let inside = Box::pin(listed_by_git(folder.join(&path), most)).await;
        // One that cannot be read does not hide the rest.
        files.extend(inside.unwrap_or_default().into_iter().map(|file| format!("{path}/{file}")));
    }
    Ok(files)
}

/// The names that are text: the others cannot be shown, and do not hide the rest.
fn names(list: &[u8]) -> impl Iterator<Item = &str> {
    let names = list.split(|byte| *byte == 0).filter(|name| !name.is_empty());
    names.filter_map(|name| std::str::from_utf8(name).ok())
}

/// The files under `folder`, those nearest to it first, without following links.
fn walk(folder: &Path, most: usize, limit: Duration) -> Listing {
    let start = Instant::now();
    let mut files = Vec::new();
    let mut folders = VecDeque::from([(folder.to_owned(), String::new())]);
    let mut cut = false;
    'walk: while let Some((place, inside)) = folders.pop_front() {
        // One that cannot be read does not hide the rest.
        for entry in fs::read_dir(place).into_iter().flatten().flatten() {
            if files.len() >= most || start.elapsed() > limit {
                cut = true;
                break 'walk;
            }
            let (Ok(name), Ok(kind)) = (entry.file_name().into_string(), entry.file_type()) else {
                continue;
            };
            if name == ".git" || name == ".DS_Store" {
                continue;
            }
            let path = format!("{inside}{name}");
            if kind.is_dir() {
                folders.push_back((entry.path(), path + "/"));
            } else if kind.is_file() || kind.is_symlink() {
                files.push(path);
            }
        }
    }
    files.sort_unstable();
    Listing { files, cut }
}

/// What is in `file`, a path from `folder`. Fails with [`FOLDER_GONE`] without its folder.
pub async fn read(folder: &Path, file: &str) -> AppResult<Content> {
    let (folder, file) = (folder.to_owned(), file.to_owned());
    // It may be on a disk of the network.
    tokio::time::timeout(LIMIT, blocking(move || read_now(&folder, &file)))
        .await
        .map_err(|_| files_error(format!("The disk did not answer in {} s.", LIMIT.as_secs())))?
}

fn read_now(folder: &Path, file: &str) -> AppResult<Content> {
    Ok(match read_exact(folder, file)? {
        Ok(bytes) => Content::Text(match String::from_utf8(bytes) {
            Ok(text) => text,
            Err(error) => String::from_utf8_lossy(error.as_bytes()).into_owned(),
        }),
        Err(why) => why,
    })
}

/// What is in the file at `path`, that is not a link, or why it is not told.
fn bytes(path: &Path) -> std::io::Result<Result<Vec<u8>, Content>> {
    // Opening a pipe waits for who writes in it, and opening a device may do something.
    if !path.symlink_metadata()?.is_file() {
        return Ok(Err(Content::NotAFile));
    }
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW)
        .open(path)?;
    // It may be another one by now.
    let about = file.metadata()?;
    if !about.is_file() {
        return Ok(Err(Content::NotAFile));
    }
    if about.len() > MAX_SIZE {
        return Ok(Err(Content::TooLarge));
    }
    let mut bytes = Vec::with_capacity(about.len() as usize + 1);
    file.take(MAX_SIZE + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_SIZE {
        return Ok(Err(Content::TooLarge));
    }
    if bytes.contains(&0) {
        return Ok(Err(Content::Binary));
    }
    Ok(Ok(bytes))
}

/// Where `file` of `folder` really is, or why it cannot be read.
fn place(folder: &Path, file: &str) -> AppResult<Result<PathBuf, Content>> {
    let root = match folder.canonicalize() {
        Ok(root) => root,
        Err(error) if error.kind() == ErrorKind::NotFound => return Err(folder_gone()),
        Err(error) => return why_not(&error).map(Err),
    };
    match root.join(file).canonicalize() {
        Ok(path) if path.starts_with(&root) => Ok(Ok(path)),
        Ok(_) => Ok(Err(Content::Outside)),
        Err(error) => why_not(&error).map(Err),
    }
}

fn why_not(error: &std::io::Error) -> AppResult<Content> {
    match error.kind() {
        ErrorKind::NotFound | ErrorKind::NotADirectory => Ok(Content::Gone),
        ErrorKind::PermissionDenied => Ok(Content::NoPermission),
        _ => Err(files_error(error.to_string())),
    }
}

/// What came of writing a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Written {
    Done,
    /// Not written: what is there is not what was read, but this.
    Changed(Content),
}

/// Puts `text` in `file`, a path from `folder`, only if what is there still is `before`. The file has one
/// or the other whole at any moment, and keeps its permissions and attributes. Fails with
/// [`FOLDER_GONE`] without its folder.
pub async fn write(folder: &Path, file: &str, before: &str, text: &str) -> AppResult<Written> {
    if text.len() as u64 > MAX_SIZE {
        return Err(files_error("it is larger than 1 MB"));
    }
    let (folder, file) = (folder.to_owned(), file.to_owned());
    let (before, text) = (before.to_owned(), text.to_owned());
    // Without a limit: nobody would know if one that takes longer was written.
    blocking(move || write_now(&folder, &file, &before, &text)).await
}

fn write_now(folder: &Path, file: &str, before: &str, text: &str) -> AppResult<Written> {
    match read_exact(folder, file)? {
        Ok(there) if there == before.as_bytes() => {}
        _ => return Ok(Written::Changed(read_now(folder, file)?)),
    }
    let path = match place(folder, file)? {
        Ok(path) => path,
        Err(why) => return Ok(Written::Changed(why)),
    };
    let failed = |error: std::io::Error| match error.kind() {
        ErrorKind::PermissionDenied => files_error("you do not have permission to change it"),
        _ => files_error(error.to_string()),
    };
    // A file that is read-only could be replaced all the same: it is not what its owner wants.
    let old = OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW)
        .open(&path)
        .map_err(failed)?;
    // Beside it, since only in the same disk one takes the place of the other at once.
    let near = path.with_file_name(format!(".talo-{}.tmp", uuid::Uuid::new_v4()));
    let replace = || -> std::io::Result<bool> {
        let mut new = OpenOptions::new().write(true).create_new(true).mode(0o600).open(&near)?;
        new.write_all(text.as_bytes())?;
        keep_look(&old, &new)?;
        new.sync_all()?;
        // An agent may have written it meanwhile.
        if bytes(&path)?.as_deref() != Ok(before.as_bytes()) {
            return Ok(false);
        }
        fs::rename(&near, &path).map(|()| true)
    };
    let replaced = replace();
    if !matches!(replaced, Ok(true)) {
        let _ = fs::remove_file(&near);
    }
    Ok(match replaced.map_err(failed)? {
        true => Written::Done,
        false => Written::Changed(read_now(folder, file)?),
    })
}

/// Gives `new` the permissions of `old`, and what macOS keeps with it, such as its tags.
fn keep_look(old: &File, new: &File) -> std::io::Result<()> {
    #[cfg(target_os = "macos")]
    {
        use std::os::fd::AsRawFd;
        let what = libc::COPYFILE_XATTR | libc::COPYFILE_ACL;
        // SAFETY: both files are open during the call, and no state is given.
        let copied = unsafe {
            libc::fcopyfile(old.as_raw_fd(), new.as_raw_fd(), std::ptr::null_mut(), what)
        };
        let error = std::io::Error::last_os_error();
        // Some disks have none of that.
        if copied != 0 && error.raw_os_error() != Some(libc::ENOTSUP) {
            return Err(error);
        }
    }
    new.set_permissions(old.metadata()?.permissions())
}

/// The bytes of `file`, if it is one that would be shown.
fn read_exact(folder: &Path, file: &str) -> AppResult<Result<Vec<u8>, Content>> {
    let path = match place(folder, file)? {
        Ok(path) => path,
        Err(why) => return Ok(Err(why)),
    };
    match bytes(&path) {
        Ok(read) => Ok(read),
        Err(error) => why_not(&error).map(Err),
    }
}

/// Shows `file` of `folder` in the Finder.
pub async fn reveal(folder: &Path, file: &str) -> AppResult<()> {
    let path = folder.join(file);
    let there = path.clone();
    if !blocking(move || Ok(there.symlink_metadata().is_ok())).await? {
        return Err(files_error("it is no longer there"));
    }
    let mut command = search_path::command("open").await;
    command.arg("-R").arg(path).stdin(Stdio::null()).kill_on_drop(true);
    let output = tokio::time::timeout(LIMIT, command.output())
        .await
        .map_err(|_| files_error("the Finder did not answer"))?
        .map_err(|error| files_error(error.to_string()))?;
    if output.status.success() {
        return Ok(());
    }
    let reason = String::from_utf8_lossy(&output.stderr);
    Err(match reason.trim() {
        "" => files_error(output.status.to_string()),
        reason => files_error(reason),
    })
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> AppResult<T> + Send + 'static,
) -> AppResult<T> {
    tokio::task::spawn_blocking(work).await.map_err(|error| files_error(error.to_string()))?
}

fn folder_gone() -> AppError {
    AppError::new(FOLDER_GONE, "The repository folder is no longer available.")
}

fn files_error(message: impl Into<String>) -> AppError {
    AppError::new("files", message)
}
