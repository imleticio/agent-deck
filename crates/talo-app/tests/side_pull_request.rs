//! S8: the pull request of the thread's branch in the side panel.

mod common;
#[path = "common/github.rs"]
mod github;

use std::fs;
use std::time::Duration;

use github::{Place, git, open, opens, place, rest, until};
use iced::widget::text_editor::{Action, Edit};
use iced_test::selector::id;
use common::window::Window;
use talo_app::Message;
use talo_app::side_panel::pull_request::{CANCEL, CONFIRM, CREATE, CREATING, Event, NOT_SHOWN, OPEN_ON_GITHUB, RETRY};
use talo_app::side_panel::{self, Kind, TabId};
use talo_core::errors::AppError;

const LIST: &str = r#"[{"number":12,"state":"OPEN","headRefName":"feat/x","isCrossRepository":false}]"#;

/// `checks`: the `(name, conclusion)` of each; without one it runs.
fn view(title: &str, state: &str, checks: &[(&str, &str)]) -> String {
    let checks: Vec<String> = checks
        .iter()
        .map(|(name, conclusion)| {
            let status = if conclusion.is_empty() { "IN_PROGRESS" } else { "COMPLETED" };
            format!(
                r#"{{"__typename":"CheckRun","name":"{name}","workflowName":"CI","status":"{status}",
                "conclusion":"{conclusion}","detailsUrl":"https://github.com/checks/{name}"}}"#
            )
        })
        .collect();
    format!(
        r##"{{"number":12,"title":"{title}","url":"https://github.com/acme/api/pull/12","state":"{state}",
        "isDraft":false,"baseRefName":"main","headRefName":"feat/x","author":{{"login":"ana"}},
        "additions":10,"deletions":3,"changedFiles":2,"mergeable":"MERGEABLE",
        "body":"<!-- hidden -->\n\nIt does **more**.\n\n![shot](https://example.com/a.png)",
        "reviewDecision":"APPROVED",
        "reviews":[{{"author":{{"login":"bob"}},"state":"APPROVED","body":"Good work",
            "submittedAt":"2026-01-01T10:00:00Z"}}],
        "statusCheckRollup":[{}],
        "comments":[{{"author":{{"login":"eve"}},"body":"A question","createdAt":"2026-01-01T10:00:00Z"}}]}}"##,
        checks.join(",")
    )
}

/// The page of `title`, whose description, reviews and comments say those texts.
fn said(title: &str, body: &str, reviews: &[String], comments: &[String]) -> String {
    let mut page: serde_json::Value = serde_json::from_str(&view(title, "OPEN", &[])).unwrap();
    page["body"] = body.into();
    for (list, texts) in [("reviews", reviews), ("comments", comments)] {
        let one = page[list][0].clone();
        let all = texts.iter().map(|text| {
            let mut one = one.clone();
            one["body"] = text.as_str().into();
            one
        });
        page[list] = all.collect();
    }
    page.to_string()
}

async fn tell(window: &mut Window, event: Event) {
    window.send(Message::PullRequest(event)).await;
}

/// The form of a branch without a pull request.
async fn form(name: &str) -> (Window, Place, TabId) {
    let (mut window, place) = place(name).await;
    let tab = open(&mut window, Kind::PullRequest).await;
    until(&mut window, "No pull request for feat/x").await;
    rest(&mut window).await;
    (window, place, tab)
}

#[tokio::test(flavor = "multi_thread")]
async fn s8_shows_it_with_its_checks_reviews_and_comments() {
    let (mut window, place) = place("acme/shown").await;
    let checks = [("test", "SUCCESS"), ("lint", "FAILURE"), ("docs", "SUCCESS")];
    fs::write(place.github.join("list.json"), LIST).unwrap();
    fs::write(place.github.join("view.json"), view("Do more", "OPEN", &checks)).unwrap();
    open(&mut window, Kind::PullRequest).await;
    until(&mut window, "Do more").await;
    rest(&mut window).await;
    for seen in [
        "Open", "main ← feat/x", "#12 by ana", "+10", "−3", "2 files", "lint", "2 checks passed", "Approved",
        "bob", "Description", "eve", "#12 Do more",
    ] {
        assert!(window.visible(seen).is_some(), "{seen}");
    }
    assert!(window.visible(id("pull-request-text")).is_some());
    assert!(window.visible("test").is_none(), "those that passed are folded");
    assert!(!window.app.watches_checks(), "none runs");

    window.press("2 checks passed").await;
    assert!(window.moves(), "they unfold");
    rest(&mut window).await;
    window.press("docs").await;
    opens(&mut window, &place, &["https://github.com/checks/docs"]).await;
    window.press(OPEN_ON_GITHUB).await;
    let links = ["https://github.com/checks/docs", "https://github.com/acme/api/pull/12"];
    opens(&mut window, &place, &links).await;

    // It is read again when it is shown, and what was unfolded stays; what fails says so over it.
    fs::write(place.github.join("view.json"), view("Do less", "MERGED", &checks)).unwrap();
    window.press(id("pull-request-refresh")).await;
    until(&mut window, "Do less").await;
    assert!(window.visible("Merged").is_some() && window.visible("docs").is_some());
    fs::write(place.github.join("error"), "error connecting to api.github.com").unwrap();
    window.press(id("pull-request-refresh")).await;
    until(&mut window, "No connection with GitHub. Check the network and try again.").await;
    assert!(window.visible("Do less").is_some());
    fs::remove_file(place.github.join("error")).unwrap();
    rest(&mut window).await;
    window.press(RETRY).await;
    for _ in 0..100 {
        if window.visible(RETRY).is_none() {
            break;
        }
        window.wait(Duration::from_millis(50)).await;
    }
    rest(&mut window).await;
    assert!(window.visible(RETRY).is_none() && window.visible("Do less").is_some());
}

#[tokio::test(flavor = "multi_thread")]
async fn s8_a_text_nested_without_end_is_not_drawn() {
    let (mut window, place) = place("acme/nested").await;
    fs::write(place.github.join("list.json"), LIST).unwrap();
    let write = |page: String| fs::write(place.github.join("view.json"), page).unwrap();
    let short = ["Short".to_owned()];
    let stairs: String = (0..400).map(|step| format!("{}- a\r", "  ".repeat(step))).collect();
    let hostile = [
        ">".repeat(60_000), "> * ".repeat(15_000), "1. ".repeat(20_000), "- [ ] ".repeat(10_000) + "a", stairs,
    ];
    for (turn, hostile) in hostile.into_iter().enumerate() {
        let title = format!("Title {turn}");
        let hostile = [hostile];
        write(match turn {
            0 => said(&title, &hostile[0], &short, &short),
            1 => said(&title, "Short", &hostile, &short),
            _ => said(&title, "Short", &short, &hostile),
        });
        if turn == 0 {
            open(&mut window, Kind::PullRequest).await;
        } else {
            window.press(id("pull-request-refresh")).await;
        }
        until(&mut window, &title).await;
        rest(&mut window).await;
        assert_eq!(window.count(NOT_SHOWN), 1, "{turn}: only that one");
    }
    // As deep as it may be, it is drawn; what is only far from the margin is not deep.
    let quotes = format!("{}bottom", "> ".repeat(50));
    let far = format!("- a\n- b\n\n```\n{}code\n```\n\n{}", " ".repeat(300), "-".repeat(80));
    write(said("Do more", &quotes, &[far], &["- a\n".repeat(60)]));
    window.press(id("pull-request-refresh")).await;
    until(&mut window, "Do more").await;
    rest(&mut window).await;
    assert_eq!(window.count(NOT_SHOWN), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn s8_a_text_with_too_many_parts_is_left_on_github() {
    let (mut window, place) = place("acme/parts").await;
    fs::write(place.github.join("list.json"), LIST).unwrap();
    let table = format!("{}|\n{}|\n{}", "|a".repeat(500), "|-".repeat(500), "|a\n".repeat(500));
    let images = format!("|a|\n|-|\n|{}|", "![](b)".repeat(5_000));
    let small = "|a|b|\n|-|-|\n|c|d|".to_owned();
    let page = said("Do more", &table, &[small], &[images]);
    fs::write(place.github.join("view.json"), page).unwrap();
    open(&mut window, Kind::PullRequest).await;
    until(&mut window, "Do more").await;
    rest(&mut window).await;
    assert_eq!(window.count(NOT_SHOWN), 2, "the table and the images, not the small one");
    window.press(id("pull-request-not-shown")).await;
    opens(&mut window, &place, &["https://github.com/acme/api/pull/12"]).await;

    // Each one is small, but not all of them.
    let reviews: Vec<String> = (0..40).map(|place| format!("Review {place}")).collect();
    let comments = vec!["- a\n".repeat(400); 20];
    fs::write(place.github.join("view.json"), said("Do less", "Short", &reviews, &comments)).unwrap();
    window.press(id("pull-request-refresh")).await;
    until(&mut window, "Do less").await;
    rest(&mut window).await;
    let left = window.count(NOT_SHOWN);
    assert!((10..20).contains(&left), "{left}");
    assert_eq!(window.count("10 earlier reviews on GitHub"), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn s8_running_checks_are_watched_only_while_they_are_seen() {
    let (mut window, place) = place("acme/watched").await;
    fs::write(place.github.join("list.json"), LIST).unwrap();
    fs::write(place.github.join("view.json"), view("Do more", "OPEN", &[("test", "")])).unwrap();
    open(&mut window, Kind::PullRequest).await;
    until(&mut window, "test").await;
    window.send(Message::WindowFocused(false)).await;
    assert!(!window.app.watches_checks());
    window.send(Message::WindowFocused(true)).await;
    assert!(window.app.watches_checks());
    window.send(Message::Open(place.other.clone())).await;
    assert!(!window.app.watches_checks());
    window.send(Message::Open(place.thread.clone())).await;
    assert!(window.app.watches_checks());

    fs::write(place.github.join("view.json"), view("Do more", "OPEN", &[("test", "SUCCESS")])).unwrap();
    tell(&mut window, Event::Watch).await;
    until(&mut window, "1 check passed").await;
    assert!(!window.app.watches_checks());
    rest(&mut window).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn s8_shown_again_and_again_it_is_read_once_and_then_after_a_while() {
    let (mut window, place, _) = form("acme/calm").await;
    let reads = || {
        let log = fs::read_to_string(place.github.join("log")).unwrap();
        log.matches("list\n").count()
    };
    assert_eq!(reads(), 1);
    for _ in 0..5 {
        window.send(Message::WindowFocused(true)).await;
    }
    assert_eq!(reads(), 1);
    tokio::time::sleep(Duration::from_secs(3)).await;
    window.wait(Duration::from_millis(500)).await;
    assert_eq!(reads(), 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn s8_it_asks_before_it_publishes_and_then_pushes_and_creates() {
    let (mut window, place, tab) = form("acme/publish").await;
    assert!(window.visible("Add the thing").is_some(), "the last commit");
    tell(&mut window, Event::Draft(tab)).await;
    window.press(CREATE).await;
    let question =
        "Push feat/x to origin and open a draft pull request on acme/publish into main?";
    assert!(window.visible(question).is_some());
    let published = |place: &Place| git(&place.bare, &["branch", "--list", "feat/x"]);
    window.press(CANCEL).await;
    assert!(window.visible(question).is_none());
    window.press(CREATE).await;
    window.send(Message::Escape).await;
    assert!(window.visible(question).is_none());
    // Without the question it does nothing.
    tell(&mut window, Event::Create(tab)).await;
    assert_eq!(published(&place), "");
    assert!(!fs::read_to_string(place.github.join("log")).unwrap().contains("POST"));

    window.press(CREATE).await;
    fs::write(place.github.join("sleep"), "0.3").unwrap();
    fs::write(place.github.join("view.json"), view("Add the thing", "OPEN", &[])).unwrap();
    window.press(CONFIRM).await;
    assert!(window.visible(CREATING).is_some());
    until(&mut window, "#12 by ana").await;
    assert!(published(&place).contains("feat/x"));
    let log = fs::read_to_string(place.github.join("log")).unwrap();
    assert!(log.contains("title=Add the thing\n") && log.contains("draft=true\n"), "{log}");
    assert!(log.contains("body=- Add the thing\n"), "{log}");
    fs::write(place.github.join("sleep"), "0").unwrap();
    rest(&mut window).await;
    assert!(window.visible(CREATE).is_none());
}

#[tokio::test(flavor = "multi_thread")]
async fn s8_the_question_goes_if_what_it_asks_changes() {
    let (mut window, place, tab) = form("acme/moved").await;
    let refresh = async |window: &mut Window| {
        tell(window, Event::Refresh(tab)).await;
        window.wait(Duration::from_millis(500)).await;
        rest(window).await;
    };
    // The same again: it stays.
    window.press(CREATE).await;
    refresh(&mut window).await;
    assert!(window.visible(CONFIRM).is_some());
    // The title and the description were those of the last commit.
    git(&place.folder, &["commit", "-q", "--allow-empty", "-m", "Another"]);
    refresh(&mut window).await;
    assert!(window.visible("Another").is_some() && window.visible(CONFIRM).is_none());

    // What was written does not go with a commit, but it does with its branch.
    tell(&mut window, Event::Title(tab, "My title".into())).await;
    window.press(CREATE).await;
    git(&place.folder, &["commit", "-q", "--allow-empty", "-m", "One more"]);
    refresh(&mut window).await;
    assert!(window.visible("My title").is_some() && window.visible(CONFIRM).is_some());
    git(&place.folder, &["switch", "-q", "-c", "feat/y"]);
    refresh(&mut window).await;
    assert!(window.visible("No pull request for feat/y").is_some());
    assert!(window.visible(CONFIRM).is_none());
    tell(&mut window, Event::Create(tab)).await;
    window.wait(Duration::from_millis(500)).await;
    assert_eq!(git(&place.bare, &["branch", "--list", "feat/*"]), "");
    assert!(!fs::read_to_string(place.github.join("log")).unwrap().contains("POST"));
}

#[tokio::test(flavor = "multi_thread")]
async fn s8_what_is_written_survives_and_a_failure_says_why() {
    let (mut window, place, tab) = form("acme/kept").await;
    tell(&mut window, Event::Title(tab, "My title".into())).await;
    let paste = Action::Edit(Edit::Paste(std::sync::Arc::new("More. ".to_owned())));
    tell(&mut window, Event::Body(tab, paste)).await;
    window.send(Message::Open(place.other.clone())).await;
    assert!(window.visible("My title").is_none());
    window.send(Message::Open(place.thread.clone())).await;
    window.send(Message::SidePanel(side_panel::Event::Launcher)).await;
    window.send(Message::SidePanel(side_panel::Event::Choose(tab))).await;
    git(&place.folder, &["commit", "-q", "--allow-empty", "-m", "Another"]);
    tell(&mut window, Event::Refresh(tab)).await;
    window.wait(Duration::from_millis(500)).await;
    assert!(window.visible("My title").is_some());

    git(&place.folder, &["push", "-q", "origin", "feat/x"]);
    tell(&mut window, Event::Refresh(tab)).await;
    window.wait(Duration::from_millis(500)).await;
    fs::write(place.github.join("refused"), "gh: Validation Failed (HTTP 422)").unwrap();
    window.press(CREATE).await;
    assert!(
        window.visible("Open a pull request on acme/kept into main?").is_some(),
        "there is nothing to push"
    );
    window.press(CONFIRM).await;
    until(&mut window, "Validation Failed (HTTP 422)").await;
    window.wait(Duration::from_millis(500)).await;
    rest(&mut window).await;
    assert!(window.visible("Validation Failed (HTTP 422)").is_some());
    assert!(window.visible("My title").is_some());
    let log = fs::read_to_string(place.github.join("log")).unwrap();
    assert!(log.contains("title=My title\n") && log.contains("body=More. - Add the thing\n"), "{log}");

    tell(&mut window, Event::Title(tab, " ".into())).await;
    rest(&mut window).await;
    assert!(window.visible("Validation Failed (HTTP 422)").is_none());
    window.press(CREATE).await;
    assert!(window.visible(CONFIRM).is_none(), "it needs a title");
}

#[tokio::test(flavor = "multi_thread")]
async fn s8_says_why_there_is_none() {
    let (mut window, place) = place("acme/none").await;
    fs::write(place.github.join("error"), "To get started, please run:  gh auth login").unwrap();
    fs::write(place.github.join("code"), "4").unwrap();
    let tab = open(&mut window, Kind::PullRequest).await;
    until(&mut window, "Not signed in to GitHub").await;
    assert!(window.visible("Run gh auth login in a terminal and try again.").is_some());
    rest(&mut window).await;
    fs::remove_file(place.github.join("error")).unwrap();
    git(&place.folder, &["switch", "-q", "main"]);
    window.press(RETRY).await;
    until(&mut window, "main is the default branch").await;
    git(&place.folder, &["switch", "-q", "--detach"]);
    window.press(RETRY).await;
    until(&mut window, "No branch is checked out").await;
    git(&place.folder, &["remote", "set-url", "origin", "https://example.com/a/b"]);
    window.press(RETRY).await;
    until(&mut window, "Not a GitHub repository").await;
    fs::remove_dir_all(&place.folder).unwrap();
    window.press(RETRY).await;
    until(&mut window, "The repository folder is no longer available.").await;
    // There were five reads, and each `Retry` is another one.
    for (request, seen) in [(5, false), (7, true)] {
        let result = Err(AppError::new("not_installed", "No such file"));
        window.press(RETRY).await;
        tell(&mut window, Event::Read { tab, request, result }).await;
        assert_eq!(window.visible("GitHub CLI is not available").is_some(), seen, "{request}");
    }
    rest(&mut window).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn s8_a_late_answer_is_ignored() {
    let (mut window, place) = place("acme/late").await;
    fs::write(place.github.join("sleep"), "0.4").unwrap();
    let first = open(&mut window, Kind::PullRequest).await;
    assert!(window.visible("No pull request for feat/x").is_none());
    window.send(Message::SidePanel(side_panel::Event::Close(first))).await;
    fs::write(place.github.join("sleep"), "0").unwrap();
    fs::write(place.github.join("list.json"), LIST).unwrap();
    fs::write(place.github.join("view.json"), view("Do more", "OPEN", &[])).unwrap();
    let second = open(&mut window, Kind::PullRequest).await;
    assert_ne!(first, second);
    until(&mut window, "Do more").await;
    window.wait(Duration::from_secs(1)).await;
    assert!(window.visible("Do more").is_some());
    let late = Event::Read { tab: second, request: 0, result: Err(AppError::new("github", "too late")) };
    tell(&mut window, late).await;
    assert_eq!(window.count("too late"), 0);
}
