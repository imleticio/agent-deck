use std::path::Path;
use std::process::Stdio;
use std::time::{Duration, SystemTime};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::sync::Semaphore;

use crate::errors::{AppError, AppResult};
use crate::git::{git, head_branch, recent_commits};
use crate::search_path;

const PR_FIELDS: &str = "number,title,body,state,isDraft,baseRefName,headRefName,headRefOid,mergeable,mergeStateStatus,reviewDecision,statusCheckRollup,isCrossRepository";
const ACTIVITY_PR_FIELDS: &str = "number,title,isDraft,headRefName,baseRefName,reviewDecision,state,createdAt,closedAt,mergedAt,mergeCommit,author,mergedBy";

/// The error kinds of a folder that can have no pull request.
pub const NO_FOLDER: &str = "no_folder";
pub const NO_REPOSITORY: &str = "no_repository";
pub const NO_ORIGIN: &str = "no_origin";
pub const NOT_GITHUB: &str = "not_github";
pub const DETACHED: &str = "detached";
/// The error kinds of `gh`, besides `github` for the rest.
pub const NOT_INSTALLED: &str = "not_installed";
pub const AUTHENTICATION: &str = "authentication";
pub const OFFLINE: &str = "offline";
pub const TIMEOUT: &str = "timeout";
pub const NOT_FOUND: &str = "not_found";
/// The branch has commits that origin does not, and nobody said to push them.
pub const PUSH_NEEDED: &str = "push_needed";

/// How long git may take with the network; a push may run the checks of the repository.
const PUSH_LIMIT: Duration = Duration::from_secs(300);

/// How many linked items are read at the same time.
static READS: Semaphore = Semaphore::const_new(4);

/// What GitHub takes as a title and as a text.
const MAX_TITLE: usize = 256;
const MAX_BODY: usize = 65536;

pub async fn github_open_entity(path: String, kind: String, number: u64) -> AppResult<()> {
    if !matches!(kind.as_str(), "pr" | "issue") || number == 0 {
        return Err(AppError::new("github", "Invalid GitHub entity."));
    }
    let (repository, _) = context(path).await?;
    run_gh_output(
        std::ffi::OsStr::new("gh"),
        &[
            &kind,
            "view",
            &number.to_string(),
            "--repo",
            &format!("github.com/{repository}"),
            "--web",
        ],
        None,
    )
    .await?;
    Ok(())
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullRequest {
    number: u64,
    title: String,
    #[serde(default)]
    body: String,
    state: String,
    is_draft: bool,
    base_ref_name: String,
    head_ref_name: String,
    head_ref_oid: String,
    mergeable: String,
    merge_state_status: String,
    review_decision: String,
    status_check_rollup: Option<Vec<Value>>,
    is_cross_repository: bool,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RepositoryInfo {
    name_with_owner: String,
    merge_commit_allowed: bool,
    squash_merge_allowed: bool,
    rebase_merge_allowed: bool,
    viewer_permission: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GitHubStatus {
    repository: String,
    branch: String,
    pull_request: Option<PullRequest>,
    merge_methods: Vec<String>,
    can_merge: bool,
    merge_block_reason: Option<String>,
}

async fn gh(args: &[&str]) -> AppResult<Value> {
    run_gh(std::ffi::OsStr::new("gh"), args).await
}

async fn run_gh(executable: &std::ffi::OsStr, args: &[&str]) -> AppResult<Value> {
    let output = run_gh_output(executable, args, None).await?;
    if output.is_empty() {
        return Ok(Value::Null);
    }
    serde_json::from_slice(&output)
        .map_err(|_| AppError::new("github", "GitHub returned an unexpected response."))
}

async fn run_gh_output(
    executable: &std::ffi::OsStr,
    args: &[&str],
    path: Option<&str>,
) -> AppResult<Vec<u8>> {
    let mut command = search_path::command(executable).await;
    if let Some(path) = path {
        command.current_dir(path);
    }
    command
        .args(args)
        .env("GH_HOST", "github.com")
        .env("GH_PROMPT_DISABLED", "1")
        .env("GH_PAGER", "cat")
        .stdin(Stdio::null())
        .kill_on_drop(true);
    let output = tokio::time::timeout(Duration::from_secs(30), command.output())
        .await
        .map_err(|_| {
            AppError::new(
                TIMEOUT,
                "GitHub did not respond in time. Refresh the panel to check the current PR state.",
            )
        })?
        .map_err(|error| {
            AppError::new(
                NOT_INSTALLED,
                format!("GitHub CLI is unavailable. Install gh and run gh auth login. {error}"),
            )
        })?;
    if !output.status.success() {
        let message = String::from_utf8_lossy(&output.stderr);
        let message = message.trim().trim_start_matches("gh: ").to_owned();
        return Err(AppError::new(
            if output.status.code() == Some(4) {
                AUTHENTICATION
            } else {
                failure(&message)
            },
            if message.is_empty() {
                "GitHub request failed.".into()
            } else {
                message
            },
        ));
    }
    Ok(output.stdout)
}

/// The kind of error that gh's `message` is about.
fn failure(message: &str) -> &'static str {
    let message = message.to_lowercase();
    let says = |words: &[&str]| words.iter().any(|words| message.contains(words));
    if says(&["http 401", "gh auth login"]) {
        AUTHENTICATION
    } else if says(&["http 404"]) {
        NOT_FOUND
    } else if says(&[
        "error connecting to",
        "no such host",
        "could not resolve host",
        "network is unreachable",
        "connection refused",
        "connection reset",
        "i/o timeout",
        "tls handshake timeout",
    ]) {
        OFFLINE
    } else {
        "github"
    }
}

/// Whether `name` is an `owner/repository` that can be part of an address.
fn is_repository(name: &str) -> bool {
    let is_part = |part: &str| {
        let letter = |c: u8| c.is_ascii_alphanumeric() || b"-_.".contains(&c);
        !matches!(part, "" | "." | "..") && part.bytes().all(letter)
    };
    name.split_once('/').is_some_and(|(owner, name)| is_part(owner) && is_part(name))
}

fn github_remote(url: &str) -> AppResult<String> {
    // It may have who signs in, which is not shown anywhere.
    let https = url.trim().strip_prefix("https://").map(|rest| {
        let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
        let host = host.rsplit_once('@').map_or(host, |(_, host)| host);
        (host, path)
    });
    let path = https
        .and_then(|(host, path)| (host == "github.com").then_some(path))
        .or_else(|| url.trim().strip_prefix("git@github.com:"))
        .or_else(|| url.trim().strip_prefix("ssh://git@github.com/"))
        .ok_or_else(|| {
            AppError::new(
                NOT_GITHUB,
                "The origin remote is not a github.com repository.",
            )
        })?;
    let name = path.trim_end_matches('/').trim_end_matches(".git");
    if !is_repository(name) {
        return Err(AppError::new(
            NOT_GITHUB,
            "The GitHub remote address is invalid.",
        ));
    }
    Ok(name.to_owned())
}

/// The `owner/repository` that the origin of the folder is. Blocking.
fn origin(path: &str) -> AppResult<String> {
    if !Path::new(path).is_dir() {
        return Err(AppError::new(
            NO_FOLDER,
            "The repository folder is no longer available.",
        ));
    }
    if git(path, &["rev-parse", "--git-dir"]).is_err() {
        return Err(AppError::new(
            NO_REPOSITORY,
            "The selected folder is not a working Git repository.",
        ));
    }
    let remote = git(path, &["remote", "get-url", "origin"]).map_err(|_| {
        AppError::new(
            NO_ORIGIN,
            "Choose a Git repository with a GitHub origin remote.",
        )
    })?;
    github_remote(&remote)
}

/// The name on GitHub of the repository of `folder`, by its origin; `None` if it is not there. Nothing
/// goes to the network.
pub async fn repository_name(folder: &Path) -> Option<String> {
    let folder = folder.to_string_lossy().into_owned();
    let name = blocking(move || origin(&folder)).await.ok()?;
    name.split_once('/').map(|(_, name)| name.to_owned())
}

/// [`origin`] and the branch that is checked out.
async fn context(path: String) -> AppResult<(String, String)> {
    blocking(move || {
        let repository = origin(&path)?;
        let branch = head_branch(&path).map_err(|_| {
            AppError::new(DETACHED, "Check out a branch to see its pull request.")
        })?;
        Ok((repository, branch))
    })
    .await
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> AppResult<T> + Send + 'static,
) -> AppResult<T> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|error| AppError::new("github", error.to_string()))?
}

fn decode<T: serde::de::DeserializeOwned>(value: Value) -> AppResult<T> {
    serde_json::from_value(value)
        .map_err(|_| AppError::new("github", "GitHub returned incomplete pull request data."))
}

fn methods(info: &RepositoryInfo) -> Vec<String> {
    [
        ("squash", info.squash_merge_allowed),
        ("merge", info.merge_commit_allowed),
        ("rebase", info.rebase_merge_allowed),
    ]
    .into_iter()
    .filter(|(_, allowed)| *allowed)
    .map(|(method, _)| method.to_owned())
    .collect()
}

fn block_reason(pr: &PullRequest, permission: &str) -> Option<String> {
    let reason = if pr.state != "OPEN" {
        "This pull request is no longer open."
    } else if pr.is_draft {
        "This pull request is a draft."
    } else if !matches!(permission, "WRITE" | "MAINTAIN" | "ADMIN") {
        "Your GitHub account does not have merge permission."
    } else if pr.review_decision == "CHANGES_REQUESTED" {
        "A reviewer has requested changes."
    } else if pr.review_decision == "REVIEW_REQUIRED" {
        "Required reviews are still pending."
    } else if pr.mergeable != "MERGEABLE" || pr.merge_state_status != "CLEAN" {
        "GitHub is checking mergeability, or checks, conflicts or branch rules are blocking the merge."
    } else {
        return None;
    };
    Some(reason.into())
}

fn matches_target(pr: &PullRequest, branch: &str, number: Option<u64>) -> bool {
    number.map_or(
        !pr.is_cross_repository && pr.head_ref_name == branch,
        |number| pr.number == number,
    )
}

async fn status(path: String, number: Option<u64>) -> AppResult<GitHubStatus> {
    let (repository, branch) = context(path).await?;
    let info: RepositoryInfo = decode(gh(&["repo", "view", &format!("github.com/{repository}"), "--json", "nameWithOwner,mergeCommitAllowed,squashMergeAllowed,rebaseMergeAllowed,viewerPermission"]).await?)?;
    let prs: Vec<PullRequest> = if let Some(number) = number {
        vec![decode(
            gh(&[
                "pr",
                "view",
                &number.to_string(),
                "--repo",
                &format!("github.com/{repository}"),
                "--json",
                PR_FIELDS,
            ])
            .await?,
        )?]
    } else {
        decode(
            gh(&[
                "pr",
                "list",
                "--repo",
                &format!("github.com/{repository}"),
                "--head",
                &branch,
                "--state",
                "all",
                "--limit",
                "30",
                "--json",
                PR_FIELDS,
            ])
            .await?,
        )?
    };
    // Branch lookup excludes forks; an explicitly selected PR is identified by number.
    let mut matching: Vec<_> = prs
        .into_iter()
        .filter(|pr| matches_target(pr, &branch, number))
        .collect();
    matching.sort_by_key(|pr| pr.state != "OPEN");
    let pull_request = matching.into_iter().next();
    let merge_methods = methods(&info);
    let merge_block_reason = pull_request
        .as_ref()
        .and_then(|pr| block_reason(pr, &info.viewer_permission));
    let can_merge =
        pull_request.is_some() && merge_block_reason.is_none() && !merge_methods.is_empty();
    Ok(GitHubStatus {
        repository: info.name_with_owner,
        branch,
        pull_request,
        merge_methods,
        can_merge,
        merge_block_reason,
    })
}

pub async fn github_pr_status(path: String, number: Option<u64>) -> AppResult<GitHubStatus> {
    status(path, number).await
}

pub async fn github_repository(path: String) -> AppResult<Value> {
    let (repository, branch) = context(path.clone()).await?;
    let repo = format!("github.com/{repository}");
    let (info, prs, issues, recent_prs) = tokio::try_join!(
        async {
            gh(&[
                "repo",
                "view",
                &repo,
                "--json",
                "nameWithOwner,description,defaultBranchRef,isPrivate",
            ])
            .await
        },
        async {
            gh(&[
                "pr",
                "list",
                "--repo",
                &repo,
                "--state",
                "all",
                "--limit",
                "100",
                "--json",
                ACTIVITY_PR_FIELDS,
            ])
            .await
        },
        async {
            gh(&[
                "issue",
                "list",
                "--repo",
                &repo,
                "--state",
                "all",
                "--limit",
                "100",
                "--json",
                "number,title,body,labels,author,state,assignees,createdAt,updatedAt",
            ])
            .await
        },
        async {
            Ok::<_, AppError>(
                gh(&[
                    "pr",
                    "list",
                    "--repo",
                    &repo,
                    "--state",
                    "all",
                    "--search",
                    "is:closed sort:updated-desc",
                    "--limit",
                    "30",
                    "--json",
                    ACTIVITY_PR_FIELDS,
                ])
                .await,
            )
        }
    )?;
    let base = info["defaultBranchRef"]["name"]
        .as_str()
        .unwrap_or("")
        .to_owned();
    let branch_for_git = branch.clone();
    let (commits, published, activity) = tokio::task::spawn_blocking(move || {
        let activity = branch_activity(&path, if base.is_empty() { None } else { Some(&base) });
        if base.is_empty() || base == branch_for_git {
            return (Vec::new(), false, activity);
        }
        let published = git(
            &path,
            &[
                "rev-parse",
                "--verify",
                &format!("refs/remotes/origin/{branch_for_git}"),
            ],
        )
        .ok()
            == git(&path, &["rev-parse", "HEAD"]).ok();
        let log = git(
            &path,
            &[
                "log",
                "--format=%h%x09%s",
                "--max-count=30",
                &format!("refs/remotes/origin/{base}..HEAD"),
            ],
        );
        let commits: Vec<Value> = log
            .unwrap_or_default()
            .lines()
            .filter_map(|line| {
                let (sha, title) = line.split_once('\t')?;
                Some(serde_json::json!({"sha": sha, "title": title}))
            })
            .collect();
        (commits, published, activity)
    })
    .await
    .map_err(|error| AppError::new("github", error.to_string()))?;
    let (recent_prs, activity_error) = match recent_prs {
        Ok(prs) => (prs, None),
        Err(error) => (Value::Array(Vec::new()), Some(error.message)),
    };
    let mut activity_prs: Vec<Value> = prs
        .as_array()
        .into_iter()
        .flatten()
        .take(30)
        .cloned()
        .collect();
    activity_prs.extend(recent_prs.as_array().cloned().unwrap_or_default());
    Ok(
        serde_json::json!({"info": info, "branch": branch, "pullRequests": prs, "issues": issues, "commits": commits, "published": published, "activity": activity, "activityPullRequests": activity_prs, "activityError": activity_error}),
    )
}

fn branch_activity(path: &str, base: Option<&str>) -> Value {
    let base_ref = base.and_then(|name| {
        [
            format!("refs/remotes/origin/{name}"),
            format!("refs/heads/{name}"),
        ]
        .into_iter()
        .find(|reference| git(path, &["rev-parse", "--verify", reference]).is_ok())
    });
    let range = base_ref
        .as_ref()
        .map(|reference| format!("{reference}..HEAD"));
    let ahead = range.as_ref().and_then(|range| {
        git(path, &["rev-list", "--count", range])
            .ok()?
            .parse::<u64>()
            .ok()
    });
    let history = recent_commits(path);
    let error = history.as_ref().err().map(|error| error.message.clone());
    serde_json::json!({"ahead": ahead, "commits": history.unwrap_or_default(), "error": error})
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MergeResult {
    merged: bool,
    message: String,
}

fn validate_merge(
    current: &GitHubStatus,
    repository: &str,
    number: u64,
    head_oid: &str,
    method: &str,
) -> AppResult<()> {
    let pr = current
        .pull_request
        .as_ref()
        .ok_or_else(|| AppError::new("validation", "This branch has no pull request."))?;
    if current.repository != repository || pr.number != number || pr.head_ref_oid != head_oid {
        return Err(AppError::new(
            "validation",
            "The repository or PR changed. Refresh before merging.",
        ));
    }
    if !current.can_merge
        || !current
            .merge_methods
            .iter()
            .any(|allowed| allowed == method)
    {
        return Err(AppError::new(
            "validation",
            current
                .merge_block_reason
                .as_deref()
                .unwrap_or("This merge method is not available."),
        ));
    }
    Ok(())
}

pub async fn github_merge_pr(
    path: String,
    repository: String,
    number: u64,
    head_oid: String,
    method: String,
) -> AppResult<MergeResult> {
    let current = status(path, Some(number)).await?;
    validate_merge(&current, &repository, number, &head_oid, &method)?;
    let value = gh(&[
        "api",
        "--hostname",
        "github.com",
        "--method",
        "PUT",
        &format!("repos/{repository}/pulls/{number}/merge"),
        "--raw-field",
        &format!("sha={head_oid}"),
        "--raw-field",
        &format!("merge_method={method}"),
    ])
    .await?;
    let merged = value
        .get("merged")
        .and_then(Value::as_bool)
        .ok_or_else(|| {
            AppError::new(
                "github",
                "The merge result is unknown. Refresh before retrying.",
            )
        })?;
    Ok(MergeResult {
        merged,
        message: value
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("Refresh to see the current PR state.")
            .into(),
    })
}

/// Where an issue or a pull request is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ItemState {
    Open,
    Draft,
    Merged,
    /// A pull request that was not merged.
    Closed,
    /// An issue that was solved.
    Completed,
    NotPlanned,
}

/// What a reviewer said last.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReviewState {
    Approved,
    ChangesRequested,
    Commented,
    Dismissed,
}

/// What the reviews amount to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    Approved,
    ChangesRequested,
    Required,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheckState {
    Failed,
    Running,
    Passed,
    Skipped,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Review {
    pub author: String,
    pub state: ReviewState,
    pub text: String,
    pub at: Option<SystemTime>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Check {
    pub name: String,
    /// Of GitHub Actions.
    pub workflow: Option<String>,
    pub state: CheckState,
    pub url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Comment {
    pub author: String,
    pub text: String,
    pub at: Option<SystemTime>,
}

/// A pull request with all that is shown of it. Its texts are somebody else's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PullRequestDetails {
    pub number: u64,
    pub title: String,
    pub url: String,
    pub state: ItemState,
    pub base: String,
    pub head: String,
    pub author: String,
    pub additions: u64,
    pub deletions: u64,
    pub files: u64,
    pub body: String,
    pub decision: Option<Decision>,
    pub reviews: Vec<Review>,
    pub checks: Vec<Check>,
    pub comments: Vec<Comment>,
    /// It cannot be merged until they are solved.
    pub conflicts: bool,
}

/// What a new pull request of a branch would be.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Proposal {
    pub repository: String,
    pub branch: String,
    /// The default branch.
    pub base: String,
    /// The branches of origin it can go to, the default one first.
    pub bases: Vec<String>,
    /// The subject of the last commit.
    pub title: String,
    /// The template of the repository, or else the subjects of the commits.
    pub body: String,
    /// As far as this folder knows, origin has all its commits.
    pub pushed: bool,
}

/// What there is for the branch of a folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BranchPullRequest {
    Found(Box<PullRequestDetails>),
    Missing(Proposal),
    /// Nothing can be proposed from it.
    DefaultBranch(String),
}

/// The pull request of the branch checked out in `folder`; an open one, or else the last one. With
/// `number`, that one: the lists of GitHub may be late.
pub async fn branch_pull_request(
    folder: String,
    number: Option<u64>,
) -> AppResult<BranchPullRequest> {
    const FIELDS: &str = "number,title,url,state,isDraft,baseRefName,headRefName,author,additions,deletions,changedFiles,body,reviewDecision,reviews,statusCheckRollup,comments,mergeable";
    let (origin, branch) = context(folder.clone()).await?;
    let repo = format!("github.com/{origin}");
    let number = match number {
        Some(number) => Some(number),
        None => {
            let fields = "number,state,headRefName,isCrossRepository";
            let ask = [
                "pr", "list", "--repo", &repo, "--head", &branch, "--state", "all", "--limit", "30",
                "--json", fields,
            ];
            let found = gh(&ask).await?;
            // One of a fork may have a branch with the same name.
            let own = found.as_array().into_iter().flatten().filter(|pr| {
                pr["headRefName"] == branch.as_str() && pr["isCrossRepository"] != true
            });
            own.max_by_key(|pr| (pr["state"] == "OPEN", pr["number"].as_u64()))
                .and_then(|pr| pr["number"].as_u64())
        }
    };
    if let Some(number) = number {
        let ask = ["pr", "view", &number.to_string(), "--repo", &repo, "--json", FIELDS];
        let details = details(&gh(&ask).await?).ok_or_else(|| {
            AppError::new("github", "GitHub returned incomplete pull request data.")
        })?;
        return Ok(BranchPullRequest::Found(Box::new(details)));
    }
    let info = gh(&["repo", "view", &repo, "--json", "nameWithOwner,defaultBranchRef"]).await?;
    let (Some(repository), Some(base)) = (
        info["nameWithOwner"].as_str().map(str::to_owned),
        info["defaultBranchRef"]["name"].as_str().filter(|base| !base.is_empty()).map(str::to_owned),
    ) else {
        return Err(AppError::new("github", "The repository has no default branch."));
    };
    if branch == base {
        return Ok(BranchPullRequest::DefaultBranch(branch));
    }
    blocking(move || Ok(BranchPullRequest::Missing(proposal(&folder, repository, branch, base)))).await
}

fn text_of(value: &Value) -> String {
    value.as_str().unwrap_or_default().to_owned()
}

/// The account of `value`; GitHub shows a deleted one as `ghost`.
fn author(value: &Value) -> String {
    let login = value["author"]["login"].as_str().filter(|login| !login.is_empty());
    login.unwrap_or("ghost").to_owned()
}

fn time(value: &Value) -> Option<SystemTime> {
    Some(chrono::DateTime::parse_from_rfc3339(value.as_str()?).ok()?.into())
}

fn details(pr: &Value) -> Option<PullRequestDetails> {
    let list = |key: &str| pr[key].as_array().cloned().unwrap_or_default();
    let comments = list("comments");
    let comments = comments.iter().filter(|comment| comment["isMinimized"] != true);
    Some(PullRequestDetails {
        number: pr["number"].as_u64()?,
        title: text_of(&pr["title"]),
        url: pr["url"].as_str()?.to_owned(),
        state: match pr["state"].as_str()? {
            "MERGED" => ItemState::Merged,
            "CLOSED" => ItemState::Closed,
            _ if pr["isDraft"] == true => ItemState::Draft,
            _ => ItemState::Open,
        },
        base: text_of(&pr["baseRefName"]),
        head: text_of(&pr["headRefName"]),
        author: author(pr),
        additions: pr["additions"].as_u64().unwrap_or(0),
        deletions: pr["deletions"].as_u64().unwrap_or(0),
        files: pr["changedFiles"].as_u64().unwrap_or(0),
        body: text_of(&pr["body"]),
        decision: match pr["reviewDecision"].as_str() {
            Some("APPROVED") => Some(Decision::Approved),
            Some("CHANGES_REQUESTED") => Some(Decision::ChangesRequested),
            Some("REVIEW_REQUIRED") => Some(Decision::Required),
            _ => None,
        },
        reviews: reviews(&list("reviews")),
        checks: checks(&list("statusCheckRollup")),
        comments: comments
            .map(|comment| Comment {
                author: author(comment),
                text: text_of(&comment["body"]),
                at: time(&comment["createdAt"]),
            })
            .collect(),
        conflicts: pr["mergeable"] == "CONFLICTING",
    })
}

/// Those that say something, and the last one of each reviewer.
fn reviews(list: &[Value]) -> Vec<Review> {
    let all: Vec<Review> = list
        .iter()
        .filter_map(|review| {
            let state = match review["state"].as_str()? {
                "APPROVED" => ReviewState::Approved,
                "CHANGES_REQUESTED" => ReviewState::ChangesRequested,
                "DISMISSED" => ReviewState::Dismissed,
                "COMMENTED" => ReviewState::Commented,
                // Not sent yet.
                _ => return None,
            };
            Some(Review {
                author: author(review),
                state,
                text: text_of(&review["body"]),
                at: time(&review["submittedAt"]),
            })
        })
        .collect();
    // A comment without a text only says that somebody was there; it does not take back an approval.
    let replaced = |place: usize| {
        let review = &all[place];
        let mut others = all.iter().enumerate().filter(|(_, other)| other.author == review.author);
        others.any(|(other, said)| {
            let decided = said.state != ReviewState::Commented;
            if review.state == ReviewState::Commented { decided || other > place } else { decided && other > place }
        })
    };
    let kept = all.iter().enumerate();
    kept.filter(|(place, review)| !review.text.trim().is_empty() || !replaced(*place))
        .map(|(_, review)| review.clone())
        .collect()
}

/// A check is a `CheckRun` of an app or a `StatusContext` that somebody posted, with other names for the
/// same. Of one that ran again only the last time counts. One may also run twice for the same commit, for
/// the push and for the pull request: of those, the one that keeps it from being merged.
fn checks(list: &[Value]) -> Vec<Check> {
    struct Ran {
        start: String,
        run: Option<String>,
        blocks: u8,
        check: Check,
    }
    let mut checks: Vec<Ran> = Vec::new();
    for value in list {
        let text = |key: &str| value[key].as_str().filter(|text| !text.is_empty());
        let (name, state, url) = if value["__typename"] == "StatusContext" || value["context"].is_string()
        {
            let state = match text("state") {
                Some("SUCCESS") => CheckState::Passed,
                Some("PENDING" | "EXPECTED") => CheckState::Running,
                _ => CheckState::Failed,
            };
            (text("context"), state, text("targetUrl"))
        } else {
            let state = match (text("status"), text("conclusion")) {
                (Some("COMPLETED"), Some("SUCCESS")) => CheckState::Passed,
                (Some("COMPLETED"), Some("SKIPPED" | "NEUTRAL")) => CheckState::Skipped,
                (Some("COMPLETED"), _) => CheckState::Failed,
                _ => CheckState::Running,
            };
            (text("name"), state, text("detailsUrl"))
        };
        let check = Check {
            name: name.unwrap_or("Check").to_owned(),
            workflow: text("workflowName").map(str::to_owned),
            state,
            url: url.map(str::to_owned),
        };
        let blocks = match state {
            // The next run of a workflow may cancel the one before.
            CheckState::Failed if text("conclusion") != Some("CANCELLED") => 2,
            CheckState::Running => 1,
            _ => 0,
        };
        let run = url.and_then(|url| url.split_once("/actions/runs/"));
        let run = run.map(|(_, run)| run.chars().take_while(char::is_ascii_digit).collect());
        let start = text("startedAt").unwrap_or_default().to_owned();
        let ran = Ran { start, run, blocks, check };
        let same = |there: &&mut Ran| {
            there.check.name == ran.check.name && there.check.workflow == ran.check.workflow
        };
        match checks.iter_mut().find(same) {
            Some(there) => {
                let apart = there.run.is_some() && ran.run.is_some() && there.run != ran.run;
                let by = |ran: &Ran| (if apart { ran.blocks } else { 0 }, ran.start.clone());
                if by(there) <= by(&ran) {
                    *there = ran;
                }
            }
            None => checks.push(ran),
        }
    }
    checks.into_iter().map(|ran| ran.check).collect()
}

/// Reads the folder for what a new pull request of `branch` would say. Blocking.
fn proposal(folder: &str, repository: String, branch: String, base: String) -> Proposal {
    let list = ["for-each-ref", "--format=%(refname:lstrip=3)", "refs/remotes/origin/"];
    let others = git(folder, &list).unwrap_or_default();
    let others = others.lines().filter(|name| {
        !matches!(*name, "HEAD" | "") && *name != base && *name != branch
    });
    let bases = std::iter::once(base.as_str()).chain(others).map(str::to_owned).collect();
    let subjects = [format!("refs/remotes/origin/{base}"), format!("refs/heads/{base}")]
        .iter()
        .find_map(|base| {
            let range = format!("{base}..HEAD");
            git(folder, &["log", "--no-show-signature", "--reverse", "--format=%s", "--max-count=50", &range]).ok()
        })
        .unwrap_or_default();
    let title = git(folder, &["log", "--no-show-signature", "-1", "--format=%s"]).unwrap_or_default();
    let title: String = title.chars().take(MAX_TITLE).collect();
    let subjects = || {
        let lines = subjects.lines().map(|subject| format!("- {subject}"));
        lines.collect::<Vec<_>>().join("\n")
    };
    Proposal {
        body: template(folder).unwrap_or_else(subjects),
        pushed: has_commits(folder, &format!("refs/remotes/origin/{branch}")),
        repository,
        branch,
        base,
        bases,
        title,
    }
}

/// Whether `commit` has all that is checked out in `folder`.
fn has_commits(folder: &str, commit: &str) -> bool {
    git(folder, &["merge-base", "--is-ancestor", "HEAD", commit]).is_ok()
}

/// The pull request template of the repository, where GitHub looks for it.
fn template(folder: &str) -> Option<String> {
    let root = git(folder, &["rev-parse", "--show-toplevel"]).ok()?;
    [".github", "", "docs"].iter().find_map(|place| {
        let files = std::fs::read_dir(Path::new(&root).join(place)).ok()?;
        files.flatten().find_map(|file| {
            let name = file.file_name().to_str()?.to_lowercase();
            // Not a link: it could be to a file that is not of the repository.
            let is_file = file.metadata().is_ok_and(|file| file.is_file() && file.len() <= MAX_BODY as u64);
            let named = ["pull_request_template.md", "pull_request_template.txt", "pull_request_template"];
            if !is_file || !named.contains(&name.as_str()) {
                return None;
            }
            std::fs::read_to_string(file.path()).ok().filter(|text| !text.trim().is_empty())
        })
    })
}

/// A pull request to open, as it was agreed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewPullRequest {
    pub folder: String,
    pub repository: String,
    pub branch: String,
    pub base: String,
    pub title: String,
    pub body: String,
    pub draft: bool,
    /// The branch may be pushed to origin, if it needs it.
    pub push: bool,
}

/// Opens it and gives its number. The branch is pushed first if origin lacks commits of it, never by
/// force, and only if `push` says so: otherwise it fails with [`PUSH_NEEDED`].
pub async fn create_pull_request(new: NewPullRequest) -> AppResult<u64> {
    let invalid = |reason: String| Err(AppError::new("validation", reason));
    let title = new.title.trim();
    if title.is_empty() {
        return invalid("Enter a title.".into());
    }
    if title.chars().count() > MAX_TITLE {
        return invalid(format!("The title has more than {MAX_TITLE} characters."));
    }
    if new.body.chars().count() > MAX_BODY {
        return invalid(format!("The description has more than {MAX_BODY} characters."));
    }
    let (origin, branch) = context(new.folder.clone()).await?;
    if branch != new.branch {
        return invalid(format!("{branch} is checked out now, not {}.", new.branch));
    }
    if new.base == branch {
        return invalid("Choose another base branch.".into());
    }
    let repo = format!("github.com/{origin}");
    let info = gh(&["repo", "view", &repo, "--json", "nameWithOwner"]).await?;
    if info["nameWithOwner"] != new.repository.as_str() {
        return invalid(format!("The origin remote is not {} any more.", new.repository));
    }
    let (folder, base) = (new.folder.clone(), new.base.clone());
    let ahead = blocking(move || {
        let range = format!("refs/remotes/origin/{base}..HEAD");
        Ok(git(&folder, &["rev-list", "--count", &range]).ok())
    });
    if ahead.await?.as_deref() == Some("0") {
        return invalid(format!("{branch} has no commits that {} does not have.", new.base));
    }
    push(&new).await?;
    let created = gh(&[
        "api",
        "--hostname",
        "github.com",
        "--method",
        "POST",
        &format!("repos/{}/pulls", new.repository),
        "--raw-field",
        &format!("title={title}"),
        "--raw-field",
        &format!("body={}", new.body),
        "--raw-field",
        &format!("head={branch}"),
        "--raw-field",
        &format!("base={}", new.base),
        "--field",
        &format!("draft={}", new.draft),
    ])
    .await?;
    created["number"].as_u64().ok_or_else(|| {
        AppError::new("github", "GitHub did not say whether it was created. Refresh to see.")
    })
}

/// Gives origin the commits of the branch that it does not have.
async fn push(new: &NewPullRequest) -> AppResult<()> {
    let (folder, branch) = (new.folder.as_str(), new.branch.as_str());
    let address = git_online(folder, &["remote", "get-url", "--push", "origin"]).await?;
    let reference = format!("refs/heads/{branch}");
    let there = git_online(folder, &["ls-remote", address.trim(), &reference]).await?;
    let there = there.split_whitespace().next().unwrap_or_default().to_owned();
    let path = new.folder.clone();
    let has_all = blocking(move || Ok(!there.is_empty() && has_commits(&path, &there)));
    if has_all.await? {
        return Ok(());
    }
    if !new.push {
        return Err(AppError::new(
            PUSH_NEEDED,
            format!("origin does not have all the commits of {branch} yet. Try again to push them."),
        ));
    }
    let upstream = format!("{branch}@{{upstream}}");
    let follows = git_online(folder, &["rev-parse", "--verify", "--quiet", &upstream]).await.is_ok();
    let mut args = vec!["push"];
    if !follows {
        args.push("--set-upstream");
    }
    let commits = format!("{reference}:{reference}");
    args.extend(["origin", &commits]);
    git_online(folder, &args).await.map(|_| ()).map_err(|error| {
        AppError::new(error.kind, format!("Could not push {branch}: {error}"))
    })
}

/// Runs git where it may use the network: it asks for nothing and ends after a time.
async fn git_online(folder: &str, args: &[&str]) -> AppResult<String> {
    let mut command = search_path::command("git").await;
    command
        .arg("-C")
        .arg(folder)
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GCM_INTERACTIVE", "never")
        .env("SSH_ASKPASS_REQUIRE", "never")
        .stdin(Stdio::null())
        .kill_on_drop(true);
    let error = |message: String| AppError::new("git", message);
    let output = tokio::time::timeout(PUSH_LIMIT, command.output())
        .await
        .map_err(|_| error(format!("Git did not answer in {} s.", PUSH_LIMIT.as_secs())))?
        .map_err(|reason| error(format!("Could not run Git: {reason}")))?;
    if !output.status.success() {
        return Err(error(String::from_utf8_lossy(&output.stderr).trim().to_owned()));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// An issue or a pull request of github.com, by its address.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct GitHubLink {
    /// `owner/repository`.
    pub repository: String,
    pub number: u64,
    /// By its address it is a pull request; of a short one it is not known.
    pub pull: bool,
}

impl GitHubLink {
    /// A link to github.com, `owner/repo#12`, or `#12` of `repository`.
    pub fn parse(text: &str, repository: Option<&str>) -> AppResult<Self> {
        let text = text.trim();
        let invalid = |reason: &str| AppError::new("validation", reason);
        let not_one = || invalid("That is not a link to a GitHub issue or pull request.");
        let number = |text: &str| {
            let digits = !text.is_empty() && text.bytes().all(|c| c.is_ascii_digit());
            text.parse::<u64>().ok().filter(|number| digits && *number > 0).ok_or_else(not_one)
        };
        let address = ["https://", "http://"].iter().find_map(|web| text.strip_prefix(web));
        let Some(address) = address else {
            let (name, item) = text.split_once('#').ok_or_else(not_one)?;
            let number = number(item)?;
            let name = if name.is_empty() {
                let missing = "This thread has no GitHub repository: paste the whole link.";
                repository.ok_or_else(|| invalid(missing))?
            } else {
                name
            };
            if !is_repository(name) {
                return Err(not_one());
            }
            return Ok(Self { repository: name.to_owned(), number, pull: false });
        };
        let address = address.strip_prefix("www.").unwrap_or(address);
        let path = address.split(['?', '#']).next().unwrap_or_default();
        // What comes after, as `/files`, is a part of the same one.
        let mut parts = path.split('/');
        let mut next = || parts.next().unwrap_or_default();
        let (host, owner, name, kind, item) = (next(), next(), next(), next(), next());
        let repository = format!("{owner}/{name}");
        let known = host.eq_ignore_ascii_case("github.com") && matches!(kind, "issues" | "pull");
        if !known || !is_repository(&repository) {
            return Err(not_one());
        }
        Ok(Self { repository, number: number(item)?, pull: kind == "pull" })
    }

    pub fn url(&self) -> String {
        let kind = if self.pull { "pull" } else { "issues" };
        format!("https://github.com/{}/{kind}/{}", self.repository, self.number)
    }

    /// `owner/repo#12`.
    pub fn name(&self) -> String {
        format!("{}#{}", self.repository, self.number)
    }

    /// Whether both are the same one: issues and pull requests share their numbers.
    pub fn is_same(&self, other: &Self) -> bool {
        self.number == other.number && self.repository.eq_ignore_ascii_case(&other.repository)
    }
}

/// The GitHub repository of `folder`, for the short links.
pub(crate) async fn repository_of(folder: String) -> Option<String> {
    blocking(move || origin(&folder)).await.ok()
}

/// What GitHub says of a linked item.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkedItem {
    pub title: String,
    pub state: ItemState,
    pub pull: bool,
}

/// Reads the title and the state of `link`; it waits for its turn, as there may be many.
pub async fn linked_item(link: GitHubLink) -> AppResult<LinkedItem> {
    let _turn = READS.acquire().await;
    // To GitHub a pull request is an issue too, so this works for a short link of either.
    let place = format!("repos/{}/issues/{}", link.repository, link.number);
    let item = gh(&["api", "--hostname", "github.com", &place]).await.map_err(|error| {
        if error.kind == NOT_FOUND {
            return AppError::new(NOT_FOUND, "It does not exist, or your account cannot see it");
        }
        error
    })?;
    let pull = item["pull_request"].is_object();
    let state = match (item["state"].as_str(), pull) {
        (Some("open"), true) if item["draft"] == true => ItemState::Draft,
        (Some("open"), _) => ItemState::Open,
        (Some("closed"), true) if item["pull_request"]["merged_at"].is_string() => ItemState::Merged,
        (Some("closed"), true) => ItemState::Closed,
        (Some("closed"), false) => match item["state_reason"].as_str() {
            Some("not_planned" | "duplicate") => ItemState::NotPlanned,
            _ => ItemState::Completed,
        },
        _ => return Err(AppError::new("github", "GitHub returned an unexpected response.")),
    };
    Ok(LinkedItem { title: text_of(&item["title"]), state, pull })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ready() -> GitHubStatus {
        let pr = decode(serde_json::json!({"number": 7, "title": "Feature", "state": "OPEN", "isDraft": false, "baseRefName": "main", "headRefName": "feature", "headRefOid": "abc123", "mergeable": "MERGEABLE", "mergeStateStatus": "CLEAN", "reviewDecision": "APPROVED", "statusCheckRollup": [], "isCrossRepository": false})).unwrap();
        GitHubStatus {
            repository: "owner/repo".into(),
            branch: "feature".into(),
            pull_request: Some(pr),
            merge_methods: vec!["squash".into()],
            can_merge: true,
            merge_block_reason: None,
        }
    }

    #[test]
    fn merged_pull_request_keeps_description_in_frontend_payload() {
        let mut value = serde_json::to_value(ready().pull_request.unwrap()).unwrap();
        value["state"] = serde_json::json!("MERGED");
        value["body"] = serde_json::json!("## Why\nPreserve the completed work context.");
        let pr = decode(value).unwrap();
        assert!(matches_target(&pr, "main", Some(7)));
        let payload = serde_json::to_value(pr).unwrap();
        assert_eq!(payload["state"], "MERGED");
        assert_eq!(
            payload["body"],
            "## Why\nPreserve the completed work context."
        );
    }

    #[test]
    fn explicit_selection_supports_other_branches_and_forks_without_ambiguous_branch_lookup() {
        let mut current = ready();
        let pr = current.pull_request.as_mut().unwrap();
        assert!(matches_target(pr, "feature", None));
        assert!(!matches_target(pr, "main", None));
        assert!(matches_target(pr, "main", Some(7)));
        assert!(!matches_target(pr, "main", Some(8)));
        pr.is_cross_repository = true;
        assert!(!matches_target(pr, "feature", None));
        assert!(matches_target(pr, "main", Some(7)));
    }

    #[test]
    fn accepts_github_remotes_and_rejects_other_hosts_and_paths() {
        for url in [
            "https://github.com/owner/repo.git",
            "git@github.com:owner/repo.git",
            "ssh://git@github.com/owner/repo",
        ] {
            assert_eq!(github_remote(url).unwrap(), "owner/repo");
        }
        for url in [
            "https://github.com.evil.test/owner/repo",
            "https://gitlab.com/owner/repo",
            "https://github.com/owner/repo/extra",
            "git@github.com:../repo",
            "https://github.com/owner/repo?x=1",
        ] {
            assert!(github_remote(url).is_err());
        }
    }

    #[test]
    fn activity_reads_real_history_and_handles_missing_base() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().to_str().unwrap();
        git(path, &["init", "-b", "main"]).unwrap();
        let commit = [
            "-c",
            "user.name=Activity Author",
            "-c",
            "user.email=activity@example.com",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "--allow-empty",
            "-m",
            "Initial commit",
        ];
        git(path, &commit).unwrap();
        git(path, &["switch", "-c", "feature/activity"]).unwrap();
        git(path, &commit).unwrap();
        let activity = branch_activity(path, Some("main"));
        assert_eq!(activity["ahead"], 1);
        assert_eq!(activity["commits"].as_array().unwrap().len(), 2);
        assert_eq!(activity["commits"][0]["author"], "Activity Author");
        assert_eq!(activity["commits"][0]["message"], "Initial commit");
        assert_eq!(activity["commits"][0]["hash"].as_str().unwrap().len(), 40);
        assert!(activity["error"].is_null());
        assert!(branch_activity(path, Some("missing"))["ahead"].is_null());
        git(path, &["update-ref", "refs/remotes/origin/main", "HEAD"]).unwrap();
        assert_eq!(branch_activity(path, Some("main"))["ahead"], 0);
    }

    #[test]
    fn merge_is_bound_to_the_displayed_repository_pr_commit_and_method() {
        let current = ready();
        assert!(validate_merge(&current, "owner/repo", 7, "abc123", "squash").is_ok());
        for (repo, number, sha, method) in [
            ("other/repo", 7, "abc123", "squash"),
            ("owner/repo", 8, "abc123", "squash"),
            ("owner/repo", 7, "new-commit", "squash"),
            ("owner/repo", 7, "abc123", "rebase"),
        ] {
            assert!(validate_merge(&current, repo, number, sha, method).is_err());
        }
    }

    #[test]
    fn drafts_closed_prs_conflicts_reviews_and_permissions_block_merge() {
        let mut current = ready();
        let pr = current.pull_request.as_mut().unwrap();
        assert!(block_reason(pr, "WRITE").is_none());
        assert!(block_reason(pr, "READ").is_some());
        pr.is_draft = true;
        assert!(block_reason(pr, "ADMIN").is_some());
        pr.is_draft = false;
        for state in ["BLOCKED", "DIRTY", "UNKNOWN", "UNSTABLE", "BEHIND"] {
            pr.merge_state_status = state.into();
            assert!(block_reason(pr, "ADMIN").is_some());
        }
        pr.merge_state_status = "CLEAN".into();
        for review in ["CHANGES_REQUESTED", "REVIEW_REQUIRED"] {
            pr.review_decision = review.into();
            assert!(block_reason(pr, "WRITE").is_some());
        }
        pr.state = "MERGED".into();
        assert!(block_reason(pr, "WRITE").is_some());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn cli_boundary_parses_json_and_reports_auth_and_invalid_responses() {
        use std::os::unix::fs::PermissionsExt;
        let directory = tempfile::tempdir().unwrap();
        let executable = directory.path().join("fake-gh");
        std::fs::write(
            &executable,
            r#"#!/bin/sh
if [ "$GH_HOST" != "github.com" ] || [ "$GH_PROMPT_DISABLED" != "1" ]; then exit 1; fi
case "$1" in
  status) printf '%s' '{"state":"OPEN"}' ;;
  auth) printf '%s' 'Run gh auth login' >&2; exit 4 ;;
  invalid) printf '%s' 'not json' ;;
  web) printf '%s' 'Opening pull request in your browser.' ;;
esac
"#,
        )
        .unwrap();
        std::fs::set_permissions(&executable, std::fs::Permissions::from_mode(0o700)).unwrap();
        assert_eq!(
            run_gh(executable.as_os_str(), &["status"]).await.unwrap()["state"],
            "OPEN"
        );
        let error = run_gh(executable.as_os_str(), &["auth"]).await.unwrap_err();
        assert_eq!(error.kind, "authentication");
        assert!(error.message.contains("gh auth login"));
        assert!(run_gh(executable.as_os_str(), &["invalid"]).await.is_err());
        assert_eq!(
            run_gh_output(executable.as_os_str(), &["web"], directory.path().to_str())
                .await
                .unwrap(),
            b"Opening pull request in your browser."
        );
        assert_eq!(
            run_gh(directory.path().join("missing-gh").as_os_str(), &[])
                .await
                .unwrap_err()
                .kind,
            "not_installed"
        );
    }

    #[test]
    fn s8_a_check_that_fails_is_not_hidden_by_another_run_of_its_workflow() {
        let run = |run: u32, second: u32, conclusion: &str| {
            serde_json::json!({
                "__typename": "CheckRun", "name": "test", "workflowName": "CI",
                "status": "COMPLETED", "conclusion": conclusion,
                "startedAt": format!("2026-01-01T10:00:{second:02}Z"),
                "detailsUrl": format!("https://github.com/acme/api/actions/runs/{run}/job/{second}"),
            })
        };
        let state = |list: &[Value]| {
            let checks = checks(list);
            assert_eq!(checks.len(), 1);
            checks[0].state
        };
        // One for the push and one for the pull request, in any order.
        let apart = [run(1, 10, "FAILURE"), run(2, 11, "SUCCESS")];
        assert_eq!(state(&apart), CheckState::Failed);
        assert_eq!(state(&[apart[1].clone(), apart[0].clone()]), CheckState::Failed);
        assert_eq!(state(&[run(1, 10, "FAILURE"), run(1, 20, "SUCCESS")]), CheckState::Passed);
        assert_eq!(state(&[run(1, 10, "CANCELLED"), run(2, 20, "SUCCESS")]), CheckState::Passed);
    }
}
