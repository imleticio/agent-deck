//! S9: the issues and pull requests linked to a thread, against `fixtures/fake-gh.sh`.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::Command;
use std::sync::OnceLock;

use talo_core::Core;
use talo_core::github::{GitHubLink, ItemState, linked_item};
use tempfile::{TempDir, tempdir};

/// The folder of the fake `gh`, which it puts first on `PATH`.
fn fake_gh() -> &'static Path {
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
    bin.path()
}

#[test]
fn s9_reads_links_and_short_ones() {
    let parse = |text: &str| GitHubLink::parse(text, Some("acme/api")).map(|link| link.url());
    for (text, url) in [
        ("https://github.com/acme/web/issues/3", "https://github.com/acme/web/issues/3"),
        (" http://www.github.com/acme/web/pull/3/files?w=1#diff ", "https://github.com/acme/web/pull/3"),
        ("https://GitHub.com/acme/web.js/pull/12#issuecomment-1", "https://github.com/acme/web.js/pull/12"),
        ("acme/web#7", "https://github.com/acme/web/issues/7"),
        ("#12", "https://github.com/acme/api/issues/12"),
    ] {
        assert_eq!(parse(text).unwrap(), url, "{text}");
    }
    for text in [
        "", "#", "#0", "#x", "#+1", "12", "acme#1", "acme/web/x#1", "../web#1", "https://github.com/acme/web",
        "https://github.com/acme/web/issues/", "https://github.com/acme/web/tree/1",
        "https://github.com.evil.test/acme/web/issues/1", "https://evil.test/github.com/acme/web/issues/1",
        "https://me@github.com/acme/web/issues/1", "file:///acme/web/issues/1",
        "javascript:alert(1)//github.com/acme/web/issues/1", "https://github.com/acme/w%2Fb/issues/1",
        "https://github.com/acme/web/issues/99999999999999999999",
    ] {
        assert_eq!(parse(text).unwrap_err().kind, "validation", "{text}");
    }
    let alone = GitHubLink::parse("#1", None).unwrap_err();
    assert!(alone.message.contains("paste the whole link"));
}

#[tokio::test]
async fn s9_they_are_kept_with_their_thread_without_repeating_any() {
    fake_gh();
    let (data, repo) = (tempdir().unwrap(), tempdir().unwrap());
    for args in [&["init", "-q"][..], &["remote", "add", "origin", "git@github.com:acme/api.git"]] {
        assert!(Command::new("git").args(args).current_dir(repo.path()).status().unwrap().success());
    }
    let folder = Some(repo.path().to_str().unwrap().to_owned());
    let core = Core::initialize(data.path().to_owned()).unwrap();
    let thread = core.create_conversation(None, "One".into(), None).await.unwrap().id;
    let other = core.create_conversation(None, "Two".into(), None).await.unwrap().id;
    let add = async |id: &str, text: &str| {
        core.add_link(id.to_owned(), text.to_owned(), folder.clone()).await
    };
    add(&thread, "https://github.com/acme/web/pull/3").await.unwrap();
    add(&thread, "#12").await.unwrap();
    add(&other, "#12").await.unwrap();
    let again = add(&thread, "https://github.com/Acme/API/pull/12").await.unwrap_err();
    assert_eq!((again.kind, again.message.as_str()), ("duplicate", "Acme/API#12 is already linked."));
    assert_eq!(core.add_link(thread.clone(), "#5".into(), None).await.unwrap_err().kind, "validation");

    let core = Core::initialize(data.path().to_owned()).unwrap();
    let names = async |id: &str| -> Vec<String> {
        core.links(id.to_owned()).await.unwrap().iter().map(GitHubLink::name).collect()
    };
    assert_eq!(names(&thread).await, ["acme/web#3", "acme/api#12"], "in order, after a restart");
    let first = core.links(thread.clone()).await.unwrap().remove(0);
    core.remove_link(thread.clone(), first).await.unwrap();
    assert_eq!(names(&thread).await, ["acme/api#12"]);
    core.delete_conversation(thread.clone()).await.unwrap();
    assert!(names(&thread).await.is_empty(), "they go with it");
    assert_eq!(names(&other).await, ["acme/api#12"]);
}

#[tokio::test]
async fn s9_reads_the_title_and_the_state_of_each() {
    let data = fake_gh().join("data/acme/state");
    fs::create_dir_all(&data).unwrap();
    let read = async |item: &str| {
        fs::write(data.join("1.json"), item).unwrap();
        linked_item(GitHubLink::parse("acme/state#1", None).unwrap()).await
    };
    for (item, state, pull) in [
        (r#"{"title":"T","state":"open"}"#, ItemState::Open, false),
        (r#"{"title":"T","state":"closed","state_reason":"completed"}"#, ItemState::Completed, false),
        (r#"{"title":"T","state":"closed","state_reason":"not_planned"}"#, ItemState::NotPlanned, false),
        (r#"{"title":"T","state":"open","draft":true,"pull_request":{}}"#, ItemState::Draft, true),
        (r#"{"title":"T","state":"open","draft":false,"pull_request":{}}"#, ItemState::Open, true),
        (r#"{"title":"T","state":"closed","pull_request":{"merged_at":null}}"#, ItemState::Closed, true),
        (r#"{"title":"T","state":"closed","pull_request":{"merged_at":"2026-01-01T00:00:00Z"}}"#,
            ItemState::Merged, true),
    ] {
        let read = read(item).await.unwrap();
        assert_eq!((read.title.as_str(), read.state, read.pull), ("T", state, pull), "{item}");
    }
    let gone = linked_item(GitHubLink::parse("acme/state#2", None).unwrap()).await.unwrap_err();
    assert_eq!(gone.kind, "not_found");
}
