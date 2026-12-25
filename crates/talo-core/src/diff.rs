//! What changed in the folder of a thread. Git is only asked: nothing is written in the repository, not
//! even its index, nothing that it says to run is run but the filters of its files, and nothing goes to
//! the network. What it answers is read as it comes and kept only up to a limit.

use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::fs;
use std::io::{self, BufRead, BufReader, Read};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::{Duration, Instant};

use crate::errors::{AppError, AppResult};
use crate::search_path;

/// How long git may take in all.
const LIMIT: Duration = Duration::from_secs(30);

/// The most that is read of the diff of a file, in bytes: 1 MB.
pub const MAX_FILE: usize = 1_000_000;
/// The most that is kept of all the files, in bytes and in lines. The next ones are too large.
const MAX_ALL: usize = 24 * MAX_FILE;
const MAX_LINES: usize = 400_000;
/// The most files that are given.
pub const MAX_FILES: usize = 5_000;
/// The most that is read of a file that git does not have, to count its lines.
const MAX_READ: u64 = 64_000_000;

/// Where git looks for a null to say that a file is binary.
const HEAD: usize = 8_000;

/// The kind of the error of [`read`] when there is nothing to compare the branch with.
pub const NO_BASE: &str = "no-base";

/// Which changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Scope {
    /// Those of the index, those that are not in it and the new files, against `HEAD`.
    #[default]
    Uncommitted,
    /// The commits of the branch since it left its base.
    Branch,
    /// Both together.
    All,
}

/// How many lines [`Scope::All`] adds and removes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Totals {
    /// What it is compared with, as `origin/main`.
    pub base: String,
    pub added: u64,
    pub removed: u64,
}

/// The changes of a [`Scope`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Diff {
    /// `None`: a commit without a branch.
    pub branch: Option<String>,
    /// What it is compared with, as `origin/main`; `None`: with `HEAD`.
    pub base: Option<String>,
    /// By their paths.
    pub files: Vec<File>,
    /// How many files are not among them, over [`MAX_FILES`].
    pub left_out: usize,
}

impl Diff {
    /// The lines added and removed.
    pub fn counts(&self) -> (u64, u64) {
        let add = |(added, removed), file: &File| (added + file.added, removed + file.removed);
        self.files.iter().fold((0, 0), add)
    }
}

/// A file that changed. Names that are not UTF-8 have `�` in them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct File {
    pub path: String,
    /// The path it had, if it is another one.
    pub old_path: Option<String>,
    pub change: Change,
    pub added: u64,
    pub removed: u64,
    pub content: Content,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Change {
    Added,
    Modified,
    Deleted,
    Renamed,
}

impl Change {
    /// As git writes it.
    pub fn letter(self) -> char {
        match self {
            Change::Added => 'A',
            Change::Modified => 'M',
            Change::Deleted => 'D',
            Change::Renamed => 'R',
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Content {
    /// Empty: only its name or its permissions changed, or it has no lines.
    Hunks(Vec<Hunk>),
    Binary,
    /// Over [`MAX_FILE`], or after too many others.
    TooLarge,
    /// A folder with a repository of its own.
    Repository,
}

/// Lines that go together: those that changed and some around them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hunk {
    /// The number of its first line in the new file, or of the one after it if it has none there.
    pub start: u32,
    /// What it is in, as the head of a function; may be empty.
    pub within: String,
    pub lines: Vec<Line>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    pub kind: Kind,
    /// Its number before and after, if it was or is there.
    pub old: Option<u32>,
    pub new: Option<u32>,
    /// Without the line break; with the `\r` it may have.
    pub text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Same,
    Added,
    Removed,
    /// Not a line: the one before ends the file without a line break.
    NoLineBreak,
}

/// How many lines all the changes of `folder` add and remove. `None`: it has no repository, or no base
/// was found.
pub async fn totals(folder: PathBuf) -> AppResult<Option<Totals>> {
    blocking(move || {
        let git = Git::new(&folder, LIMIT)?;
        let Ok(git) = git.at_root() else {
            return Ok(None);
        };
        let Some((base, from)) = git.base() else {
            return Ok(None);
        };
        let files = git.changes(&from, None, false)?;
        let (added, removed) = Diff { files: files.files, ..Diff::default() }.counts();
        Ok(Some(Totals { base, added, removed }))
    })
    .await
}

/// The changes of `folder` that are of `scope`. Without a base for them, the error is a [`NO_BASE`].
pub async fn read(folder: PathBuf, scope: Scope) -> AppResult<Diff> {
    blocking(move || {
        let git = Git::new(&folder, LIMIT)?.at_root()?;
        let branch = git.branch();
        let (base, from) = match scope {
            Scope::Uncommitted => (None, git.head()?),
            Scope::Branch | Scope::All => {
                let no_base = || AppError::new(NO_BASE, "No base branch found");
                let (base, from) = git.base().ok_or_else(no_base)?;
                (Some(base), from)
            }
        };
        let to = (scope == Scope::Branch).then_some("HEAD");
        let Changes { mut files, left_out } = git.changes(&from, to, true)?;
        files.sort_by(|a, b| a.path.cmp(&b.path));
        Ok(Diff { branch, base, files, left_out })
    })
    .await
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> AppResult<T> + Send + 'static,
) -> AppResult<T> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|error| failed(error.to_string()))?
}

fn failed(message: impl Into<String>) -> AppError {
    AppError::new("git", message)
}

/// Git in a folder, until it is too late.
struct Git {
    folder: PathBuf,
    limit: Duration,
    deadline: Instant,
}

#[derive(Default)]
struct Changes {
    files: Vec<File>,
    left_out: usize,
}

impl Git {
    fn new(folder: &Path, limit: Duration) -> AppResult<Self> {
        if !folder.is_dir() {
            let gone = "The repository folder is no longer available.";
            return Err(AppError::new("validation", gone));
        }
        Ok(Self {
            folder: folder.to_owned(),
            limit,
            deadline: Instant::now() + limit,
        })
    }

    /// In the first folder of its repository, that the paths start from.
    fn at_root(self) -> AppResult<Self> {
        let root = self.ask(&["rev-parse", "--show-toplevel"]).map_err(|error| {
            let outside = ["not a git repository", "must be run in a work tree"];
            if outside.iter().any(|words| error.message.contains(words)) {
                let none = "The selected folder is not a working Git repository.";
                return AppError::new("validation", none);
            }
            error
        })?;
        Ok(Self { folder: root.into(), ..self })
    }

    /// Gives its answer to `read` as it comes.
    fn run<T>(
        &self,
        args: &[&str],
        read: impl FnOnce(&mut dyn BufRead) -> io::Result<T>,
    ) -> AppResult<T> {
        let mut command = search_path::blocking_command("git");
        command
            .arg("--no-optional-locks")
            // Otherwise a diff writes the index in spite of that. What only seems changed is left out here.
            .args(["-c", "diff.autoRefreshIndex=false"])
            .args(["-c", "core.fsmonitor=false", "-c", "core.quotePath=false"])
            .arg("-C")
            .arg(&self.folder)
            .args(args)
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_NO_LAZY_FETCH", "1")
            // Its errors are read.
            .env("LC_ALL", "C")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            // Ended with what it starts: a filter of the files may outlive it.
            .process_group(0);
        let mut child =
            command.spawn().map_err(|error| failed(format!("Could not run Git: {error}")))?;
        let output = child.stdout.take();
        let errors = child.stderr.take();
        let group = i32::try_from(child.id()).ok();
        let kill = || {
            if let Some(group) = group {
                // SAFETY: a plain call. It is waited for after this, so the number is still its own.
                unsafe { libc::killpg(group, libc::SIGKILL) };
            }
        };
        let (ended, end) = mpsc::channel::<()>();
        std::thread::scope(|scope| {
            let late = scope.spawn(move || {
                let left = self.deadline.saturating_duration_since(Instant::now());
                let late = end.recv_timeout(left) == Err(RecvTimeoutError::Timeout);
                if late {
                    kill();
                }
                late
            });
            // Read apart, or it would wait for that and not go on.
            let errors = scope.spawn(move || {
                let mut words = Vec::new();
                if let Some(mut errors) = errors {
                    let _ = errors.by_ref().take(4096).read_to_end(&mut words);
                    let _ = io::copy(&mut errors, &mut io::sink());
                }
                String::from_utf8_lossy(&words).trim().to_owned()
            });
            let answer = match output {
                Some(output) => read(&mut BufReader::with_capacity(1 << 16, output)),
                None => Err(io::ErrorKind::BrokenPipe.into()),
            };
            if answer.is_err() {
                kill();
            }
            let errors = errors.join().unwrap_or_default();
            drop(ended);
            if late.join().unwrap_or(false) {
                let limit = self.limit.as_secs();
                return Err(failed(format!("Git did not answer in {limit} s.")));
            }
            let status = child.wait();
            let answer = answer.map_err(|error| failed(format!("Could not read Git: {error}")))?;
            match status {
                Ok(status) if status.success() => Ok(answer),
                Ok(_) if !errors.is_empty() => Err(failed(errors)),
                Ok(status) => Err(failed(format!("Git failed: {status}"))),
                Err(error) => Err(failed(format!("Could not run Git: {error}"))),
            }
        })
    }

    /// A short answer.
    fn ask(&self, args: &[&str]) -> AppResult<String> {
        let mut words = Vec::new();
        self.run(args, |output| output.read_to_end(&mut words))?;
        let words = String::from_utf8(words)
            .map_err(|_| failed("Git returned a non-UTF-8 path or message."))?;
        Ok(words.trim_end_matches('\n').to_owned())
    }

    /// The branch that is checked out, whole also if a tag has its name.
    fn branch(&self) -> Option<String> {
        let name = self.ask(&["symbolic-ref", "--quiet", "HEAD"]).ok()?;
        Some(name.strip_prefix("refs/heads/").unwrap_or(&name).to_owned())
    }

    fn commit(&self, name: &str) -> Option<String> {
        self.ask(&["rev-parse", "--verify", "--quiet", &format!("{name}^{{commit}}")]).ok()
    }

    /// `HEAD`, or an empty tree before the first commit.
    fn head(&self) -> AppResult<String> {
        match self.commit("HEAD") {
            Some(head) => Ok(head),
            // It is not written: git knows it.
            None => self.ask(&["hash-object", "-t", "tree", "/dev/null"]),
        }
    }

    /// The default branch of `origin`, and the commit where this one left it.
    fn base(&self) -> Option<(String, String)> {
        let default =
            self.ask(&["symbolic-ref", "--quiet", "--short", "refs/remotes/origin/HEAD"]).ok();
        let names = default.into_iter().chain(["origin/main".into(), "origin/master".into()]);
        let mut found = names.filter(|name| self.commit(&format!("refs/remotes/{name}")).is_some());
        let base = found.next()?;
        let from = self.ask(&["merge-base", "HEAD", &format!("refs/remotes/{base}")]).ok()?;
        Some((base, from))
    }

    /// What changed since `from`, up to `to` or to the files as they are, with their lines if they are
    /// wanted.
    fn changes(&self, from: &str, to: Option<&str>, lines: bool) -> AppResult<Changes> {
        let mut args = vec![
            "-c",
            "diff.noprefix=false",
            "-c",
            "diff.mnemonicPrefix=false",
            "-c",
            "diff.suppressBlankEmpty=false",
            "diff",
            "--raw",
            "--numstat",
            "-z",
            "-M",
            "--no-ext-diff",
            "--no-textconv",
            "--no-color",
            // Git would be started in them, without what is said to it here.
            "--ignore-submodules=dirty",
            "--submodule=short",
            "--src-prefix=a/",
            "--dst-prefix=b/",
        ];
        if lines {
            args.extend(["--patch", "--unified=3", "--inter-hunk-context=0"]);
        }
        args.push(from);
        args.extend(to);
        args.push("--");
        let mut room = Room { bytes: MAX_ALL, lines: MAX_LINES };
        let files = self.run(&args, |output| parse(output, lines, &mut room))?;
        let mut changes = Changes { files, left_out: 0 };
        // Without their lines they are only counted, all of them.
        if lines && changes.files.len() > MAX_FILES {
            changes.left_out = changes.files.len() - MAX_FILES;
            changes.files.truncate(MAX_FILES);
        }
        if to.is_none() {
            self.add_new(&mut changes, lines, &mut room)?;
        }
        Ok(changes)
    }

    /// The files that git does not have, but the ignored ones.
    fn add_new(&self, changes: &mut Changes, lines: bool, room: &mut Room) -> AppResult<()> {
        let list = ["ls-files", "--others", "--exclude-standard", "--full-name", "-z"];
        let known = if lines { 0 } else { changes.files.len() };
        let mut paths = Vec::new();
        self.run(&list, |output| output.read_to_end(&mut paths))?;
        for path in paths.split(|byte| *byte == 0).filter(|path| !path.is_empty()) {
            if changes.files.len() - known >= MAX_FILES || Instant::now() > self.deadline {
                changes.left_out += 1;
                continue;
            }
            // It may be gone since then.
            if let Ok(file) = new_file(&self.folder, path, lines, room) {
                changes.files.push(file);
            }
        }
        Ok(())
    }
}

/// How much more is kept of all the files.
struct Room {
    bytes: usize,
    lines: usize,
}

/// The lines of a file as they come, while there is room for them.
#[derive(Default)]
struct Kept {
    hunks: Vec<Hunk>,
    bytes: usize,
    lines: usize,
    large: bool,
}

impl Kept {
    /// A line `length` long; whether it is kept.
    fn add(&mut self, length: usize, room: &mut Room) -> bool {
        let bytes = length + 1;
        if self.large {
            return false;
        }
        if self.bytes + bytes > MAX_FILE || bytes > room.bytes || room.lines == 0 {
            self.large = true;
            self.hunks = Vec::new();
            room.bytes += self.bytes;
            room.lines += self.lines;
            return false;
        }
        self.bytes += bytes;
        self.lines += 1;
        room.bytes -= bytes;
        room.lines -= 1;
        true
    }

    fn end(self) -> Content {
        if self.large { Content::TooLarge } else { Content::Hunks(self.hunks) }
    }
}

/// A file that git does not have, all of it added.
fn new_file(root: &Path, path: &[u8], lines: bool, room: &mut Room) -> io::Result<File> {
    let place = root.join(OsStr::from_bytes(path));
    let mut file = File {
        path: lossy(path),
        old_path: None,
        change: Change::Added,
        added: 0,
        removed: 0,
        content: Content::Hunks(Vec::new()),
    };
    let kind = fs::symlink_metadata(&place)?.file_type();
    if kind.is_dir() {
        file.content = Content::Repository;
        return Ok(file);
    }
    let mut kept = Kept::default();
    let mut found = Vec::new();
    let mut add = |line: &[u8], length: usize, number: u64, ends: bool| {
        if !lines || !kept.add(length, room) {
            return;
        }
        let new = u32::try_from(number).ok();
        found.push(Line { kind: Kind::Added, old: None, new, text: lossy(line) });
        if !ends {
            found.push(Line { kind: Kind::NoLineBreak, old: None, new: None, text: String::new() });
        }
    };
    if kind.is_symlink() {
        // As git: where it goes, not what is there.
        let target = fs::read_link(&place)?;
        let target = target.as_os_str().as_bytes();
        add(target, target.len(), 1, false);
        file.added = 1;
    } else if kind.is_file() {
        let mut input = BufReader::with_capacity(1 << 16, fs::File::open(&place)?);
        let start = input.fill_buf()?;
        if start[..start.len().min(HEAD)].contains(&0) {
            file.content = Content::Binary;
            return Ok(file);
        }
        if input.get_ref().metadata()?.len() > MAX_READ {
            file.content = Content::TooLarge;
            return Ok(file);
        }
        let mut line = Vec::new();
        while let Some((length, ends)) = next(&mut input, b'\n', &mut line)? {
            file.added += 1;
            add(&line, length, file.added, ends);
        }
    } else {
        return Err(io::ErrorKind::Unsupported.into());
    }
    if !found.is_empty() {
        kept.hunks.push(Hunk { start: 1, within: String::new(), lines: found });
    }
    file.content = kept.end();
    Ok(file)
}

/// Reads up to `end`, of which `kept` has at most [`MAX_FILE`] bytes: its whole length, and whether it
/// had its `end`. `None`: there is nothing left.
fn next(input: &mut dyn BufRead, end: u8, kept: &mut Vec<u8>) -> io::Result<Option<(usize, bool)>> {
    kept.clear();
    let mut length = 0;
    loop {
        let bytes = match input.fill_buf() {
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            bytes => bytes?,
        };
        if bytes.is_empty() {
            return Ok((length > 0).then_some((length, false)));
        }
        let place = bytes.iter().position(|byte| *byte == end);
        let part = &bytes[..place.unwrap_or(bytes.len())];
        kept.extend_from_slice(&part[..part.len().min(MAX_FILE.saturating_sub(kept.len()))]);
        length += part.len();
        let used = part.len() + usize::from(place.is_some());
        input.consume(used);
        if place.is_some() {
            return Ok(Some((length, true)));
        }
    }
}

fn lossy(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// What git said of a file before its lines.
struct Entry {
    path: Vec<u8>,
    old_path: Option<Vec<u8>>,
    change: Change,
    /// The same but its lines, if they changed at all: git also lists what was only written again.
    only_lines: bool,
    /// `None`: they are not counted, as those of a binary file.
    counts: Option<(u64, u64)>,
    kept: Kept,
    binary: bool,
    /// It has a part in the patch.
    seen: bool,
}

impl Entry {
    /// Whether `header`, that starts a part of the patch, is of this file.
    fn is_of(&self, header: &[u8]) -> bool {
        let old = self.old_path.as_ref().unwrap_or(&self.path);
        if header.starts_with(b"diff --git \"") || header.ends_with(b"\"") {
            // Written in another way; they come in the same order.
            let special = |byte: &u8| byte.is_ascii_control() || matches!(byte, b'"' | b'\\');
            return self.path.iter().chain(old).any(special);
        }
        header == [b"diff --git a/", &old[..], b" b/", &self.path[..]].concat()
    }
}

/// What `git diff --raw --numstat -z`, and maybe `--patch`, says.
fn parse(input: &mut dyn BufRead, patch: bool, room: &mut Room) -> io::Result<Vec<File>> {
    let mut entries = list(input)?;
    if patch {
        lines(input, &mut entries, room)?;
    }
    let mut paths = HashSet::new();
    let mut files = Vec::new();
    for entry in entries {
        // One with conflicts comes twice.
        if patch && entry.only_lines && !entry.seen || !paths.insert(entry.path.clone()) {
            continue;
        }
        let (added, removed) = entry.counts.unwrap_or_default();
        files.push(File {
            path: lossy(&entry.path),
            old_path: entry.old_path.as_deref().map(lossy),
            change: entry.change,
            added,
            removed,
            content: if entry.binary { Content::Binary } else { entry.kept.end() },
        });
    }
    Ok(files)
}

/// The files, and how many lines of each one changed.
fn list(input: &mut dyn BufRead) -> io::Result<Vec<Entry>> {
    let invalid = || io::Error::new(io::ErrorKind::InvalidData, "an unknown answer");
    let mut entries: Vec<Entry> = Vec::new();
    let mut places: HashMap<Vec<u8>, usize> = HashMap::new();
    let mut record = Vec::new();
    let mut path = Vec::new();
    // The patch comes after an empty one.
    while next(input, 0, &mut record)?.is_some() && !record.is_empty() {
        if record[0] == b':' {
            let said: Vec<&[u8]> = record[1..].split(|byte| *byte == b' ').collect();
            let [old_mode, new_mode, _, _, status] = said[..] else {
                return Err(invalid());
            };
            let change = match status.first() {
                Some(b'A' | b'C') => Change::Added,
                Some(b'D') => Change::Deleted,
                Some(b'R') => Change::Renamed,
                _ => Change::Modified,
            };
            let only_lines = status == b"M" && old_mode == new_mode;
            next(input, 0, &mut path)?.ok_or_else(invalid)?;
            let mut old_path = None;
            if matches!(status[0], b'R' | b'C') {
                let old = std::mem::take(&mut path);
                old_path = (change == Change::Renamed).then_some(old);
                next(input, 0, &mut path)?.ok_or_else(invalid)?;
            }
            places.insert(path.clone(), entries.len());
            entries.push(Entry {
                path: path.clone(),
                old_path,
                change,
                only_lines,
                counts: None,
                kept: Kept::default(),
                binary: false,
                seen: false,
            });
            continue;
        }
        let mut parts = record.splitn(3, |byte| *byte == b'\t');
        let mut count =
            || std::str::from_utf8(parts.next().unwrap_or_default()).ok()?.parse::<u64>().ok();
        let counts = (count(), count());
        let mut name = parts.next().ok_or_else(invalid)?;
        if name.is_empty() {
            // The old one, and the new one.
            next(input, 0, &mut path)?.ok_or_else(invalid)?;
            next(input, 0, &mut path)?.ok_or_else(invalid)?;
            name = &path;
        }
        if let Some(place) = places.get(name)
            && let (Some(added), Some(removed)) = counts
        {
            entries[*place].counts = Some((added, removed));
        }
    }
    Ok(entries)
}

/// The numbers of `-12,7`: where it starts and how many lines it has.
fn range(text: &str) -> Option<(u32, u32)> {
    let text = &text[1..];
    let (start, count) = text.split_once(',').unwrap_or((text, "1"));
    Some((start.parse().ok()?, count.parse().ok()?))
}

/// The patch: the parts of the files, in the order of `entries`; those where nothing changed have none.
fn lines(input: &mut dyn BufRead, entries: &mut [Entry], room: &mut Room) -> io::Result<()> {
    let mut line = Vec::new();
    let mut place = 0;
    let mut current: Option<usize> = None;
    // The next numbers, and how many lines are left of the hunk.
    let (mut old, mut new) = ((0, 0), (0, 0));
    while let Some((length, _)) = next(input, b'\n', &mut line)? {
        if line.starts_with(b"diff --git ") {
            let of = entries[place..].iter().position(|entry| entry.is_of(&line));
            // One that is another thing now, as a link, has two parts.
            let again = current.filter(|last| entries[*last].is_of(&line));
            current = again.or(of.map(|of| place + of));
            if let Some(current) = current {
                entries[current].seen = true;
                place = current + 1;
            }
            (old.1, new.1) = (0, 0);
            continue;
        }
        let Some(entry) = current.map(|current| &mut entries[current]) else {
            continue;
        };
        if line.starts_with(b"@@ ") && (old.1, new.1) == (0, 0) {
            let words = lossy(&line);
            let mut parts = words.splitn(5, ' ').skip(1);
            let ranges = (parts.next().and_then(range), parts.next().and_then(range));
            let (Some(first), Some(second)) = ranges else {
                continue;
            };
            (old, new) = (first, second);
            if !entry.kept.large {
                let within = parts.nth(1).unwrap_or_default().to_owned();
                // Without lines there, git says the one before.
                let start = if new.1 == 0 { new.0 + 1 } else { new.0 };
                entry.kept.hunks.push(Hunk { start, within, lines: Vec::new() });
            }
            continue;
        }
        if line.starts_with(b"Binary files ") && (old.1, new.1) == (0, 0) {
            entry.binary = true;
            continue;
        }
        let kind = match line.first() {
            Some(b'\\') => Kind::NoLineBreak,
            _ if (old.1, new.1) == (0, 0) => continue,
            Some(b'+') => Kind::Added,
            Some(b'-') => Kind::Removed,
            _ => Kind::Same,
        };
        let number = |side: &mut (u32, u32), there: bool| {
            there.then(|| {
                side.0 += 1;
                side.1 = side.1.saturating_sub(1);
                side.0 - 1
            })
        };
        let there = Line {
            kind,
            old: number(&mut old, matches!(kind, Kind::Same | Kind::Removed)),
            new: number(&mut new, matches!(kind, Kind::Same | Kind::Added)),
            text: String::new(),
        };
        if entry.kept.add(length, room)
            && let Some(hunk) = entry.kept.hunks.last_mut()
        {
            let text = match kind {
                Kind::NoLineBreak => String::new(),
                _ => lossy(line.get(1..).unwrap_or_default()),
            };
            hunk.lines.push(Line { text, ..there });
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn s4_git_is_ended_when_it_takes_too_long() {
        let git = Git::new(Path::new("/"), Duration::ZERO).unwrap();
        // It waits for what never comes.
        let error = git.run(&["cat-file", "--batch"], |_| {
            std::thread::sleep(Duration::from_millis(50));
            Ok(())
        });
        assert_eq!(error.unwrap_err().message, "Git did not answer in 0 s.");
    }

    #[test]
    fn s4_what_git_started_is_ended_with_it() {
        let git = Git::new(Path::new("/"), Duration::from_millis(300)).unwrap();
        let start = Instant::now();
        // It keeps the errors open, as a filter of the files may.
        let error = git.run(&["-c", "alias.slow=!sleep 20", "slow"], |output| {
            output.read_to_end(&mut Vec::new())
        });
        assert!(error.unwrap_err().message.starts_with("Git did not answer"));
        assert!(start.elapsed() < Duration::from_secs(10));
    }

    #[test]
    fn s4_what_is_kept_of_all_the_files_has_an_end() {
        let mut room = Room { bytes: 10, lines: 100 };
        let mut first = Kept::default();
        assert!(first.add(5, &mut room));
        let mut second = Kept::default();
        assert!(second.add(1, &mut room) && !second.add(4, &mut room) && !second.add(0, &mut room));
        assert_eq!(second.end(), Content::TooLarge);
        assert_eq!((room.bytes, room.lines), (4, 99), "there is room for a smaller one");
        assert_eq!(first.end(), Content::Hunks(Vec::new()));
    }
}
