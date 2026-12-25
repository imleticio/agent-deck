//! S8: the pull request of a folder's branch, against `fixtures/fake-gh.sh` and repositories whose origin
//! is a folder.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

use talo_core::github::{
    BranchPullRequest, CheckState, Decision, ItemState, NewPullRequest, ReviewState,
    branch_pull_request, create_pull_request,
};
use tempfile::{TempDir, tempdir};

/// The folder with what the fake `gh`, first on `PATH`, says of `repository`.
fn github(repository: &str) -> PathBuf {
    static FAKE: OnceLock<TempDir> = OnceLock::new();
    let bin = FAKE.get_or_init(|| {
        let bin = tempdir().unwrap();
        let program = bin.path().join("gh");
        let fake = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/fake-gh.sh");
        fs::copy(fake, &program).unwrap();
        fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
        let path = std::env::var("PATH").unwrap();
        // SAFETY: set once, before any test of this binary runs a program.
        unsafe { std::env::set_var("PATH", format!("{}:{path}", bin.path().display())) };
        bin
    });
    let data = bin.path().join("data").join(repository);
    fs::create_dir_all(&data).unwrap();
    fs::write(data.join("list.json"), "[]").unwrap();
    let repo = format!(r#"{{"nameWithOwner":"{repository}","defaultBranchRef":{{"name":"main"}}}}"#);
    fs::write(data.join("repo.json"), repo).unwrap();
    fs::write(data.join("created.json"), r#"{"number":7}"#).unwrap();
    data
}

fn git(folder: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .args(["-c", "user.name=Talo", "-c", "user.email=talo@example.com"])
        .args(["-c", "commit.gpgsign=false"])
        .args(args)
        .current_dir(folder)
        .output()
        .unwrap();
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "git {args:?}: {error}");
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

fn commit(folder: &Path, subject: &str) {
    git(folder, &["commit", "-q", "--allow-empty", "-m", subject]);
}

/// A checkout on `feat/x`, two commits over `main`, and the bare repository that it pushes to.
fn repository(name: &str) -> (TempDir, PathBuf, PathBuf) {
    let dir = tempdir().unwrap();
    let (folder, bare) = (dir.path().join("work"), dir.path().join("origin.git"));
    fs::create_dir_all(&folder).unwrap();
    git(dir.path(), &["init", "-q", "--bare", "origin.git"]);
    git(&folder, &["init", "-q", "-b", "main"]);
    commit(&folder, "first");
    git(&folder, &["remote", "add", "origin", bare.to_str().unwrap()]);
    git(&folder, &["push", "-q", "origin", "main"]);
    git(&folder, &["remote", "set-url", "origin", &format!("https://github.com/{name}.git")]);
    git(&folder, &["remote", "set-url", "--push", "origin", bare.to_str().unwrap()]);
    git(&folder, &["switch", "-q", "-c", "feat/x"]);
    commit(&folder, "add the thing");
    commit(&folder, "test the thing");
    (dir, folder, bare)
}

fn text(folder: &Path) -> String {
    folder.to_str().unwrap().to_owned()
}

fn new(name: &str, folder: &Path) -> NewPullRequest {
    NewPullRequest {
        folder: text(folder),
        repository: name.into(),
        branch: "feat/x".into(),
        base: "main".into(),
        title: "A thing".into(),
        body: "What it does; $(touch injected)".into(),
        draft: true,
        push: true,
    }
}

const VIEW: &str = r#"{"number":12,"title":"Add the thing","url":"https://github.com/acme/read/pull/12",
"state":"OPEN","isDraft":false,"baseRefName":"main","headRefName":"feat/x","author":{"login":"ana"},
"additions":10,"deletions":3,"changedFiles":2,"body":"Why","reviewDecision":"CHANGES_REQUESTED",
"mergeable":"CONFLICTING",
"reviews":[
 {"author":{"login":"bob"},"state":"COMMENTED","body":"","submittedAt":"2026-01-01T10:00:00Z"},
 {"author":{"login":"bob"},"state":"CHANGES_REQUESTED","body":"Not yet","submittedAt":"2026-01-01T11:00:00Z"},
 {"author":{"login":"eve"},"state":"APPROVED","body":"","submittedAt":"2026-01-01T11:00:00Z"},
 {"author":{"login":"eve"},"state":"COMMENTED","body":"","submittedAt":"2026-01-01T12:00:00Z"},
 {"author":null,"state":"PENDING","body":"mine","submittedAt":null}],
"statusCheckRollup":[
 {"__typename":"CheckRun","name":"test","workflowName":"CI","status":"COMPLETED","conclusion":"FAILURE","detailsUrl":"https://github.com/old","startedAt":"2026-01-01T10:00:00Z"},
 {"__typename":"CheckRun","name":"test","workflowName":"CI","status":"COMPLETED","conclusion":"SUCCESS","detailsUrl":"https://github.com/new","startedAt":"2026-01-01T11:00:00Z"},
 {"__typename":"CheckRun","name":"lint","workflowName":"CI","status":"IN_PROGRESS","conclusion":"","detailsUrl":"https://github.com/lint","startedAt":"2026-01-01T11:00:00Z"},
 {"__typename":"CheckRun","name":"docs","workflowName":"CI","status":"COMPLETED","conclusion":"SKIPPED"},
 {"__typename":"StatusContext","context":"deploy","state":"ERROR","targetUrl":"https://example.com/1"},
 {"__typename":"StatusContext","context":"sign","state":"PENDING"}],
"comments":[
 {"author":{"login":"bob"},"body":"Hi","createdAt":"2026-01-01T10:00:00Z","isMinimized":false},
 {"author":{"login":"spam"},"body":"Buy","createdAt":"2026-01-01T10:00:00Z","isMinimized":true},
 {"author":null,"body":"Gone","createdAt":"2026-01-01T10:00:00Z"}]}"#;

#[tokio::test]
async fn s8_reads_the_pull_request_of_the_branch() {
    let name = "acme/read";
    let data = github(name);
    let (_dir, folder, _) = repository(name);
    // The one of a fork with the same branch, and an older one, are not it.
    let list = r#"[{"number":30,"state":"OPEN","headRefName":"feat/x","isCrossRepository":true},
        {"number":20,"state":"MERGED","headRefName":"feat/x","isCrossRepository":false},
        {"number":12,"state":"OPEN","headRefName":"feat/x","isCrossRepository":false}]"#;
    fs::write(data.join("list.json"), list).unwrap();
    fs::write(data.join("view.json"), VIEW).unwrap();
    let found = branch_pull_request(text(&folder), None).await.unwrap();
    let BranchPullRequest::Found(pr) = found else { panic!("{found:?}") };
    let log = fs::read_to_string(data.join("log")).unwrap();
    assert!(log.contains("--head\nfeat/x\n") && log.contains("view\n12\n"), "{log}");
    assert_eq!((pr.number, pr.state, pr.author.as_str()), (12, ItemState::Open, "ana"));
    assert_eq!((pr.base.as_str(), pr.head.as_str()), ("main", "feat/x"));
    assert_eq!((pr.additions, pr.deletions, pr.files), (10, 3, 2));
    assert!(pr.conflicts);
    assert_eq!(pr.decision, Some(Decision::ChangesRequested));
    let reviews: Vec<_> = pr.reviews.iter().map(|r| (r.author.as_str(), r.state)).collect();
    let expected = [("bob", ReviewState::ChangesRequested), ("eve", ReviewState::Approved)];
    assert_eq!(reviews, expected);
    let checks: Vec<_> = pr.checks.iter().map(|c| (c.name.as_str(), c.state)).collect();
    let expected = [
        ("test", CheckState::Passed),
        ("lint", CheckState::Running),
        ("docs", CheckState::Skipped),
        ("deploy", CheckState::Failed),
        ("sign", CheckState::Running),
    ];
    assert_eq!(checks, expected);
    assert_eq!(pr.checks[0].url.as_deref(), Some("https://github.com/new"), "the last time");
    let comments: Vec<_> = pr.comments.iter().map(|c| (c.author.as_str(), c.text.as_str())).collect();
    assert_eq!(comments, [("bob", "Hi"), ("ghost", "Gone")]);
    assert!(pr.comments[0].at.is_some());

    for (state, draft, expected) in [
        ("OPEN", true, ItemState::Draft),
        ("MERGED", false, ItemState::Merged),
        ("CLOSED", true, ItemState::Closed),
    ] {
        let view = VIEW
            .replace(r#""state":"OPEN","isDraft":false"#, &format!(r#""state":"{state}","isDraft":{draft}"#));
        fs::write(data.join("view.json"), view).unwrap();
        let found = branch_pull_request(text(&folder), Some(12)).await.unwrap();
        let BranchPullRequest::Found(pr) = found else { panic!("{found:?}") };
        assert_eq!(pr.state, expected);
    }
}

#[tokio::test]
async fn s8_without_one_it_says_what_a_new_one_would_be() {
    let name = "acme/missing";
    github(name);
    let (_dir, folder, _) = repository(name);
    let missing = async || match branch_pull_request(text(&folder), None).await.unwrap() {
        BranchPullRequest::Missing(proposal) => proposal,
        other => panic!("{other:?}"),
    };
    let proposal = missing().await;
    assert_eq!((proposal.repository.as_str(), proposal.branch.as_str()), (name, "feat/x"));
    assert_eq!((proposal.base.as_str(), &proposal.bases[..]), ("main", &["main".to_owned()][..]));
    assert_eq!(proposal.title, "test the thing");
    assert_eq!(proposal.body, "- add the thing\n- test the thing");
    // The commits are not signed, but git says so with this.
    git(&folder, &["config", "log.showSignature", "true"]);
    assert_eq!(missing().await.title, "test the thing");
    git(&folder, &["tag", "feat/x"]);
    assert_eq!(missing().await.branch, "feat/x");
    git(&folder, &["tag", "-d", "feat/x"]);
    assert!(!proposal.pushed);

    fs::create_dir(folder.join(".github")).unwrap();
    fs::write(folder.join(".github/PULL_REQUEST_TEMPLATE.md"), "## Why\n").unwrap();
    git(&folder, &["push", "-q", "origin", "feat/x"]);
    let proposal = missing().await;
    assert_eq!(proposal.body, "## Why\n");
    assert!(proposal.pushed);

    git(&folder, &["switch", "-q", "main"]);
    let main = branch_pull_request(text(&folder), None).await.unwrap();
    assert_eq!(main, BranchPullRequest::DefaultBranch("main".into()));
}

#[tokio::test]
async fn s8_says_why_there_can_be_none() {
    let name = "acme/reasons";
    let data = github(name);
    let (dir, folder, _) = repository(name);
    let kind = async |folder: &Path| {
        branch_pull_request(text(folder), None).await.unwrap_err().kind
    };
    for (error, code, expected) in [
        ("To get started with GitHub CLI, please run:  gh auth login", "4", "authentication"),
        ("gh: Bad credentials (HTTP 401)", "1", "authentication"),
        ("error connecting to api.github.com\ncheck your internet connection", "1", "offline"),
        ("GraphQL: Could not resolve to a Repository", "1", "github"),
    ] {
        fs::write(data.join("error"), error).unwrap();
        fs::write(data.join("code"), code).unwrap();
        assert_eq!(kind(&folder).await, expected, "{error}");
    }
    git(&folder, &["switch", "-q", "--detach"]);
    assert_eq!(kind(&folder).await, "detached");
    git(&folder, &["remote", "set-url", "origin", "https://me:secret@example.com/acme/x"]);
    let error = branch_pull_request(text(&folder), None).await.unwrap_err();
    assert_eq!(error.kind, "not_github");
    assert!(!error.message.contains("secret"));
    git(&folder, &["remote", "remove", "origin"]);
    assert_eq!(kind(&folder).await, "no_origin");
    assert_eq!(kind(dir.path()).await, "no_repository");
    assert_eq!(kind(&dir.path().join("gone")).await, "no_folder");
}

#[tokio::test]
async fn s8_creating_one_pushes_the_branch_only_if_it_may_and_needs_it() {
    let name = "acme/create";
    let data = github(name);
    let (_dir, folder, bare) = repository(name);
    let head = git(&folder, &["rev-parse", "HEAD"]);

    let not_agreed = NewPullRequest { push: false, ..new(name, &folder) };
    assert_eq!(create_pull_request(not_agreed).await.unwrap_err().kind, "push_needed");
    assert_eq!(git(&bare, &["branch", "--list", "feat/x"]), "", "nothing was published");
    assert!(!fs::read_to_string(data.join("log")).unwrap().contains("POST"));

    assert_eq!(create_pull_request(new(name, &folder)).await.unwrap(), 7);
    assert_eq!(git(&bare, &["rev-parse", "feat/x"]), head);
    assert_eq!(git(&folder, &["config", "branch.feat/x.remote"]), "origin");
    let log = fs::read_to_string(data.join("log")).unwrap();
    let sent = "POST\nrepos/acme/create/pulls\n--raw-field\ntitle=A thing\n--raw-field\n\
        body=What it does; $(touch injected)\n--raw-field\nhead=feat/x\n--raw-field\nbase=main\n\
        --field\ndraft=true\n--\n";
    assert!(log.ends_with(sent), "{log}");

    // Now origin has it all, so nothing has to be pushed.
    let agreed = NewPullRequest { push: false, ..new(name, &folder) };
    assert_eq!(create_pull_request(agreed).await.unwrap(), 7);
}

#[tokio::test]
async fn s8_it_never_forces_and_a_refusal_says_why() {
    let name = "acme/refused";
    let data = github(name);
    let (_dir, folder, bare) = repository(name);
    let error = async |new| create_pull_request(new).await.unwrap_err().to_string();
    let good = new(name, &folder);
    let empty = NewPullRequest { title: "  ".into(), ..good.clone() };
    assert_eq!(error(empty).await, "Enter a title.");
    let other = NewPullRequest { branch: "feat/y".into(), ..good.clone() };
    assert_eq!(error(other).await, "feat/x is checked out now, not feat/y.");
    let other = NewPullRequest { repository: "acme/other".into(), ..good.clone() };
    assert_eq!(error(other).await, "The origin remote is not acme/other any more.");
    fs::write(data.join("refused"), "gh: A pull request already exists (HTTP 422)").unwrap();
    assert!(error(good.clone()).await.contains("already exists"));

    git(&folder, &["commit", "-q", "--amend", "--allow-empty", "-m", "rewritten"]);
    let there = git(&bare, &["rev-parse", "feat/x"]);
    assert!(error(good.clone()).await.starts_with("Could not push feat/x:"));
    assert_eq!(git(&bare, &["rev-parse", "feat/x"]), there);

    git(&folder, &["reset", "-q", "--hard", "main"]);
    assert_eq!(error(good).await, "feat/x has no commits that main does not have.");
}
