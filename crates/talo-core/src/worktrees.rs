//! Reading what git has in a folder without getting in the way of anyone (HU #38, HU #7): it takes no
//! lock that an agent may want, ends after a time limit, and never blocks the caller.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use tokio::sync::Semaphore;

use crate::errors::{AppError, AppResult};
use crate::git::{STATUS, parse_status};
use crate::search_path;

/// How long git may take for one answer.
pub const LIMIT: Duration = Duration::from_secs(15);

/// The error kind of a folder that is in no repository's checkout.
pub const NOT_A_REPOSITORY: &str = "not_a_repository";

/// How many repositories are looked at in the background at the same time ([`look`], [`changes`]).
const TURNS: usize = 4;

static LOOKS: Semaphore = Semaphore::const_new(TURNS);

/// Characters of a commit that is shown.
const SHORT: usize = 7;

/// A checkout of a repository: the main one or another.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Worktree {
    /// Its root, without links.
    pub path: PathBuf,
    pub head: Head,
    /// Its folder is there. Git lists those deleted by hand until it is told to forget them.
    pub exists: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Head {
    Branch(String),
    /// On a commit, by its first characters.
    Detached(String),
}

/// What `git worktree list --porcelain` says of each one, as it is.
#[derive(Debug, PartialEq, Eq)]
struct Listed {
    path: PathBuf,
    /// `None`: a repository without a checkout of its own.
    head: Option<Head>,
}

/// The worktrees of the repository that `folder` is in, the main one first; never empty. Fails with
/// [`NOT_A_REPOSITORY`] if it is in none.
pub async fn worktrees(folder: &Path) -> AppResult<Vec<Worktree>> {
    worktrees_within(folder, LIMIT).await
}

/// [`worktrees`] with another time limit for each question.
pub async fn worktrees_within(folder: &Path, limit: Duration) -> AppResult<Vec<Worktree>> {
    let places = [
        "rev-parse",
        "--show-toplevel",
        "--absolute-git-dir",
        "--git-common-dir",
    ];
    let places = git(folder, &places, limit).await?;
    let list = git(folder, &["worktree", "list", "--porcelain"], limit).await?;
    let main = match submodule_data(&places, &list) {
        Some(data) => checkout_of(data, limit).await?,
        None => None,
    };
    let folder = folder.to_owned();
    // It looks at the disk, which may be slow too.
    tokio::task::spawn_blocking(move || arrange(&folder, &places, &list, main))
        .await
        .map_err(|error| git_error(error.to_string()))?
}

/// [`worktrees`] when it is not urgent: it waits for its turn, so that a few slow repositories do not
/// fill the machine with git.
pub async fn look(folder: &Path) -> AppResult<Vec<Worktree>> {
    let _turn = LOOKS.acquire().await;
    worktrees(folder).await
}

/// How many files of the worktree `folder` were changed or are not tracked. Waits for its turn, as
/// [`look`]. What is changed inside a submodule does not count: git would be started in it, without
/// what [`git`] says to it.
pub async fn changes(folder: &Path) -> AppResult<usize> {
    let _turn = LOOKS.acquire().await;
    let ask: Vec<_> = STATUS
        .into_iter()
        .chain(["--ignore-submodules=dirty"])
        .collect();
    Ok(parse_status(&git(folder, &ask, LIMIT).await?)?.len())
}

/// A branch of the repository itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Branch {
    pub name: String,
    /// The worktree it is checked out in.
    pub checkout: Option<PathBuf>,
}

/// The branches of a repository, the last one with a commit first.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Branches {
    pub local: Vec<Branch>,
    /// Those of origin that are not here, as they were when it was last asked, without `origin/`.
    pub origin: Vec<String>,
}

/// The branches of the repository that `folder` is in.
pub async fn branches(folder: &Path) -> AppResult<Branches> {
    const LOCAL: &str = "refs/heads/";
    const ORIGIN: &str = "refs/remotes/origin/";
    let ask = [
        "for-each-ref",
        "--sort=-committerdate",
        "--format=%(refname)%09%(symref)%09%(worktreepath)",
        LOCAL,
        ORIGIN,
    ];
    let list = git(folder, &ask, LIMIT).await?;
    let mut branches = Branches::default();
    for line in list.lines() {
        let mut parts = line.splitn(3, '\t');
        let (Some(name), Some(symbolic)) = (parts.next(), parts.next()) else {
            continue;
        };
        let checkout = parts.next().filter(|path| !path.is_empty()).map(PathBuf::from);
        if let Some(name) = name.strip_prefix(LOCAL) {
            branches.local.push(Branch { name: name.to_owned(), checkout });
        } else if let Some(name) = name.strip_prefix(ORIGIN).filter(|_| symbolic.is_empty()) {
            branches.origin.push(name.to_owned());
        }
    }
    let Branches { local, origin } = &mut branches;
    origin.retain(|name| !local.iter().any(|branch| branch.name == *name));
    Ok(branches)
}

/// Lets `time` pass, for who looks again and again.
pub async fn pause(time: Duration) {
    tokio::time::sleep(time).await;
}

/// Which of `worktrees` the folder is in: the one with the longest path, as one may be inside another.
/// The paths are compared as they are; [`resolved`] takes the links out.
pub fn innermost<'a>(
    folder: &Path,
    worktrees: impl IntoIterator<Item = &'a Path>,
) -> Option<usize> {
    let worktrees = worktrees.into_iter().enumerate();
    let around = worktrees.filter(|(_, path)| folder.starts_with(path));
    around
        .max_by_key(|(_, path)| path.components().count())
        .map(|(index, _)| index)
}

/// The data of the submodule that `places` and `list` are of, asked in another worktree of it: git lists
/// that folder as if it were the main checkout.
fn submodule_data<'a>(places: &'a str, list: &str) -> Option<&'a Path> {
    let mut places = places.lines().skip(1);
    let (own, shared) = (places.next()?, places.next()?);
    let main = parse(list).into_iter().next()?;
    (own != shared && main.head.is_some() && main.path == Path::new(shared))
        .then(|| Path::new(shared))
}

/// Where the main checkout of the submodule with this data is, if it says so. Its files are read apart:
/// in the repository, git refuses to say it if the checkout was deleted.
async fn checkout_of(data: &Path, limit: Duration) -> AppResult<Option<PathBuf>> {
    let read = async |file: &str| {
        let file = data.join(file).to_string_lossy().into_owned();
        let ask = [
            "config",
            "--file",
            &file,
            "--default=",
            "--get",
            "core.worktree",
        ];
        git(Path::new("/"), &ask, limit).await
    };
    // It is in the first one, which may not be there, after `git sparse-checkout`.
    let own = read("config.worktree").await.unwrap_or_default();
    let checkout = if own.is_empty() || own == "\n" {
        read("config").await?
    } else {
        own
    };
    let checkout = checkout.trim_end_matches('\n');
    Ok((!checkout.is_empty()).then(|| data.join(checkout)))
}

/// `submodule`: the main checkout of one, when git does not list it.
fn arrange(
    folder: &Path,
    places: &str,
    list: &str,
    submodule: Option<PathBuf>,
) -> AppResult<Vec<Worktree>> {
    let mut places = places.lines();
    let (Some(root), Some(own), Some(shared)) = (places.next(), places.next(), places.next())
    else {
        return Err(git_error("Git returned an incomplete answer."));
    };
    let is_main = resolved(Path::new(own)) == resolved(&folder.join(shared));
    let mut listed = parse(list);
    if let Some(main) = listed.first_mut()
        && main.head.is_some()
        && !main.path.join(".git").exists()
    {
        // The data of a submodule is in another repository, and git takes that for its checkout.
        match submodule.filter(|checkout| checkout.join(".git").exists()) {
            _ if is_main => main.path = root.into(),
            Some(checkout) => main.path = checkout,
            None => main.head = None,
        }
    }
    let mut worktrees: Vec<Worktree> = listed
        .into_iter()
        .filter_map(|Listed { path, head }| {
            Some(Worktree {
                exists: path.is_dir(),
                path: resolved(&path),
                head: head?,
            })
        })
        .collect();
    // Without a main checkout, another one takes its place.
    if let Some(first) = worktrees.iter().position(|worktree| worktree.exists) {
        worktrees[..=first].rotate_right(1);
        return Ok(worktrees);
    }
    Err(git_error("Git lists no folder of this repository."))
}

fn parse(list: &str) -> Vec<Listed> {
    list.split("\n\n")
        .filter_map(|entry| {
            let value = |key: &str| {
                entry
                    .lines()
                    .find_map(|line| line.strip_prefix(key)?.strip_prefix(' '))
            };
            let branch = value("branch").map(|name| {
                Head::Branch(name.strip_prefix("refs/heads/").unwrap_or(name).to_owned())
            });
            let commit =
                value("HEAD").map(|commit| Head::Detached(commit.chars().take(SHORT).collect()));
            Some(Listed {
                path: value("worktree")?.into(),
                head: branch.or(commit),
            })
        })
        .collect()
}

/// `path` without links, as two paths of the same folder are compared. Of what is not there, the part
/// that is.
pub fn resolved(path: &Path) -> PathBuf {
    if let Ok(real) = path.canonicalize() {
        return real;
    }
    match (path.parent(), path.file_name()) {
        (Some(parent), Some(name)) => resolved(parent).join(name),
        _ => path.to_owned(),
    }
}

/// What git answers in `folder`. What it starts is ended if the time passes, or if nobody waits. Nobody
/// asked for it, so it runs nothing that the repository says to and downloads nothing. Only the filters
/// of its files (git-lfs, git-crypt) are left: without them what is the same would seem changed.
pub(crate) async fn git(folder: &Path, args: &[&str], limit: Duration) -> AppResult<String> {
    String::from_utf8(git_bytes(folder, args, limit).await?)
        .map_err(|_| git_error("Git returned a non-UTF-8 path or message."))
}

/// [`git`], with an answer that may have names in any encoding.
pub(crate) async fn git_bytes(folder: &Path, args: &[&str], limit: Duration) -> AppResult<Vec<u8>> {
    // Waiting for the `PATH` is not git's time.
    let mut command = search_path::command("git").await;
    command
        .arg("--no-optional-locks")
        .args(["-c", "core.fsmonitor=false"])
        .arg("-C")
        .arg(folder)
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_NO_LAZY_FETCH", "1")
        // Its errors are read below.
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .kill_on_drop(true);
    let output = tokio::time::timeout(limit, command.output())
        .await
        .map_err(|_| git_error(format!("Git did not answer in {} s.", limit.as_secs())))?
        .map_err(|error| git_error(format!("Could not run Git: {error}")))?;
    if !output.status.success() {
        let error = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        let outside = ["not a git repository", "must be run in a work tree"];
        let kind = if outside.iter().any(|words| error.contains(words)) {
            NOT_A_REPOSITORY
        } else {
            "git"
        };
        return Err(AppError::new(kind, error));
    }
    Ok(output.stdout)
}

fn git_error(message: impl Into<String>) -> AppError {
    AppError::new("git", message)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hu7_ca3_a_folder_is_in_the_innermost_worktree_around_it() {
        let worktrees = ["/dev/api", "/dev/api/trees/login", "/dev/api-2"].map(Path::new);
        let spot = |folder: &str| innermost(Path::new(folder), worktrees);
        assert_eq!(spot("/dev/api"), Some(0));
        assert_eq!(spot("/dev/api/src"), Some(0));
        assert_eq!(spot("/dev/api/trees/login"), Some(1));
        assert_eq!(spot("/dev/api/trees/login/src"), Some(1));
        assert_eq!(spot("/dev/api/trees/login-2"), Some(0));
        assert_eq!(spot("/dev/api-2/src"), Some(2));
        assert_eq!(spot("/dev/web"), None);
        assert_eq!(spot("/dev"), None);
    }

    #[test]
    fn hu38_reads_what_git_lists() {
        // From git 2.50, with a path with spaces, a locked one and one deleted by hand.
        let list = "worktree /dev/my api\n\
             HEAD 1f0c3a9d2b7e4c5a6b8d9e0f1a2b3c4d5e6f7a8b\n\
             branch refs/heads/main\n\
             \n\
             worktree /dev/api fix\n\
             HEAD abc1234d2b7e4c5a6b8d9e0f1a2b3c4d5e6f7a8b\n\
             detached\n\
             locked on another disk\n\
             \n\
             worktree /dev/gone\n\
             HEAD 1f0c3a9d2b7e4c5a6b8d9e0f1a2b3c4d5e6f7a8b\n\
             branch refs/heads/feat/one\n\
             prunable gitdir file points to non-existent location\n\n";
        let listed = |path: &str, head| Listed {
            path: path.into(),
            head: Some(head),
        };
        assert_eq!(
            parse(list),
            [
                listed("/dev/my api", Head::Branch("main".into())),
                listed("/dev/api fix", Head::Detached("abc1234".into())),
                listed("/dev/gone", Head::Branch("feat/one".into())),
            ]
        );
        let bare = parse("worktree /dev/api.git\nbare\n\n");
        assert_eq!(bare[0].head, None);
    }
}
