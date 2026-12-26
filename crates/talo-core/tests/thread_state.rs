//! HU #6 CA1–CA4 and HU #36: the state, section, order and times of the threads, with the time as an argument.

use std::time::{Duration, SystemTime};

use talo_core::models::RunResult;
use talo_core::services::thread_state::{
    Activity, Section, State, age, arrange, first_line, running_time, timestamp, together,
};

const NOW: Duration = Duration::from_secs(1_800_000_000);

fn ago(seconds: u64) -> SystemTime {
    SystemTime::UNIX_EPOCH + NOW - Duration::from_secs(seconds)
}

/// Seen, not running, waiting for nothing, last active `seconds` ago.
fn idle(seconds: u64) -> Activity {
    Activity {
        approval: false,
        question: false,
        unseen: None,
        running: None,
        last: ago(seconds),
        pinned: None,
        settled: None,
        terminal: None,
    }
}

fn running(seconds: u64) -> Activity {
    Activity {
        running: Some(Duration::from_secs(seconds)),
        ..idle(0)
    }
}

#[test]
fn ca1_the_state_with_the_highest_priority_wins() {
    let mut thread = Activity {
        approval: true,
        question: true,
        unseen: Some(RunResult::Failed),
        ..running(125)
    };
    let label = |thread: &Activity| thread.state().label(thread, ago(0));
    assert_eq!(thread.state(), State::Approval);
    assert_eq!(label(&thread), "Approval");
    thread.approval = false;
    assert_eq!(thread.state(), State::Question);
    assert_eq!(label(&thread), "Question");
    thread.question = false;
    assert_eq!(thread.state(), State::Failed);
    assert_eq!(label(&thread), "Failed");
    thread.unseen = Some(RunResult::Completed);
    assert_eq!(thread.state(), State::Working);
    assert_eq!(label(&thread), "Working 2m");
    thread.running = None;
    assert_eq!(thread.state(), State::Done);
    assert_eq!(label(&thread), "Done");
    thread.unseen = None;
    assert_eq!(thread.state(), State::Idle);
    assert_eq!(label(&thread), "now");
}

#[test]
fn ca1_the_time_since_the_last_activity() {
    for (seconds, label) in [
        (0, "now"),
        (59, "now"),
        (60, "1m"),
        (2 * 60 + 59, "2m"),
        (59 * 60 + 59, "59m"),
        (3 * 3600, "3h"),
        (24 * 3600 - 1, "23h"),
        (5 * 24 * 3600, "5d"),
        (400 * 24 * 3600, "400d"),
    ] {
        assert_eq!(age(ago(seconds), ago(0)), label, "{seconds}");
    }
    // The clock was set back.
    assert_eq!(age(ago(0), ago(100)), "now");
}

#[test]
fn ca5_the_time_of_a_run() {
    for (seconds, label) in [
        (0, "0s"),
        (12, "12s"),
        (59, "59s"),
        (60, "1m"),
        (2 * 60 + 5, "2m"),
        (3600 - 1, "59m"),
        (3600, "1h"),
        (3600 + 5 * 60 + 9, "1h 5m"),
        (26 * 3600 + 60, "26h 1m"),
    ] {
        assert_eq!(running_time(Duration::from_secs(seconds)), label);
    }
}

#[test]
fn ca3_only_a_run_that_waits_for_nothing_is_working() {
    let approval = Activity {
        approval: true,
        ..running(1)
    };
    let question = Activity {
        question: true,
        ..running(1)
    };
    assert_eq!(running(1).section(), Section::Working);
    assert_eq!(approval.section(), Section::Active);
    assert_eq!(question.section(), Section::Active);
    assert_eq!(idle(1).section(), Section::Active);
}

#[test]
fn ca4_active_puts_first_who_waits_then_the_failed_ones_then_the_latest() {
    let unseen = |result, seconds| Activity {
        unseen: Some(result),
        ..idle(seconds)
    };
    let approval = |seconds| Activity {
        approval: true,
        last: ago(seconds),
        ..running(1)
    };
    let question = |seconds| Activity {
        question: true,
        last: ago(seconds),
        ..running(1)
    };
    let threads = arrange([
        ("idle 5", idle(5)),
        ("done 50", unseen(RunResult::Completed, 50)),
        ("failed 80", unseen(RunResult::Failed, 80)),
        ("idle 1", idle(1)),
        ("approval 90", approval(90)),
        ("failed 70", unseen(RunResult::Failed, 70)),
        ("question 60", question(60)),
        ("approval 10", approval(10)),
        ("idle 5 too", idle(5)),
    ]);
    let names: Vec<&str> = threads.active.iter().map(|(name, _)| *name).collect();
    assert_eq!(
        names,
        [
            "approval 10",
            "question 60",
            "approval 90",
            "failed 70",
            "failed 80",
            "idle 1",
            // At the same time: as they came.
            "idle 5",
            "idle 5 too",
            "done 50",
        ]
    );
    assert!(threads.working.is_empty());
}

#[test]
fn ca4_working_puts_first_the_reply_that_started_last() {
    let threads = arrange([
        ("long", running(300)),
        ("new", running(2)),
        ("middle", running(60)),
    ]);
    let names: Vec<&str> = threads.working.iter().map(|(name, _)| *name).collect();
    assert_eq!(names, ["new", "middle", "long"]);
    assert!(threads.active.is_empty());
}

#[test]
fn hu36_ca1_ca3_ca4_a_settled_thread_is_in_settled_unless_something_happens_in_it() {
    let settled = Activity {
        settled: Some(ago(5)),
        ..idle(100)
    };
    let approval = Activity {
        approval: true,
        ..settled
    };
    let question = Activity {
        question: true,
        ..settled
    };
    let working = Activity {
        running: Some(Duration::from_secs(1)),
        ..settled
    };
    assert_eq!(settled.section(), Section::Settled);
    assert_eq!(approval.section(), Section::Active);
    assert_eq!(question.section(), Section::Active);
    assert_eq!(working.section(), Section::Working);
    assert!(approval.is_pending() && question.is_pending() && working.is_pending());
    let failed = Activity {
        unseen: Some(RunResult::Failed),
        ..idle(1)
    };
    assert!(!settled.is_pending() && !failed.is_pending());
}

#[test]
fn hu36_ca1_settled_puts_first_the_last_one_settled_whatever_its_activity() {
    let settled = |since, last| Activity {
        settled: Some(ago(since)),
        ..idle(last)
    };
    let threads = arrange([
        ("old", settled(300, 1)),
        ("new", settled(2, 900)),
        ("middle", settled(60, 300)),
        ("active", idle(5)),
    ]);
    let names: Vec<&str> = threads.settled.iter().map(|(name, _)| *name).collect();
    assert_eq!(names, ["new", "middle", "old"]);
    assert_eq!(threads.active.len(), 1);
}

#[test]
fn hu36_ca5_pinned_keeps_any_state_and_puts_first_who_waits_then_the_last_pinned() {
    let pinned = |since, thread| Activity {
        pinned: Some(ago(since)),
        ..thread
    };
    let approval = Activity {
        approval: true,
        ..running(1)
    };
    let question = Activity {
        question: true,
        ..running(1)
    };
    let failed = Activity {
        unseen: Some(RunResult::Failed),
        ..idle(1)
    };
    let threads = arrange([
        ("idle", pinned(30, idle(900))),
        ("working", pinned(10, running(1))),
        ("question", pinned(90, question)),
        ("failed", pinned(20, failed)),
        ("approval", pinned(80, approval)),
        ("not pinned", approval),
    ]);
    let names: Vec<&str> = threads.pinned.iter().map(|(name, _)| *name).collect();
    assert_eq!(names, ["approval", "question", "working", "failed", "idle"]);
    assert_eq!(threads.active.len(), 1);
    assert!(threads.working.is_empty() && threads.settled.is_empty());
}

#[test]
fn ca2_the_first_line_is_the_first_one_that_says_something() {
    assert_eq!(first_line("cargo test -p api"), Some("cargo test -p api"));
    assert_eq!(first_line("\n  \n  one  \ntwo"), Some("one"));
    // The input of a tool without its own card, as JSON.
    assert_eq!(first_line("{\n  \"url\": \"x\"\n}"), Some("\"url\": \"x\""));
    assert_eq!(first_line("añadir"), Some("añadir"));
    for nothing in ["", " \n ", "{}"] {
        assert_eq!(first_line(nothing), None);
    }
}

#[test]
fn a_stored_time_is_read_and_one_that_is_not_a_time_is_the_oldest() {
    let expected = SystemTime::UNIX_EPOCH + Duration::from_micros(1_767_225_600_500_000);
    assert_eq!(timestamp("2026-01-01T00:00:00.500000Z"), expected);
    assert_eq!(timestamp(""), SystemTime::UNIX_EPOCH);
}

#[test]
fn hu7_ca1_ca3_together_nothing_is_apart_but_the_settled_ones() {
    let failed = Activity {
        unseen: Some(RunResult::Failed),
        ..idle(500)
    };
    let pinned = Activity {
        pinned: Some(ago(9)),
        ..idle(900)
    };
    let settled = Activity {
        settled: Some(ago(9)),
        ..idle(1)
    };
    let threads = [
        ("old", idle(600)),
        ("settled", settled),
        ("works", running(60)),
        ("failed", failed),
        ("pinned", pinned),
    ];
    let (listed, apart) = together(threads);
    let names = |threads: &[(&'static str, Activity)]| {
        threads.iter().map(|(name, _)| *name).collect::<Vec<_>>()
    };
    assert_eq!(names(&listed), ["pinned", "failed", "works", "old"]);
    assert_eq!(names(&apart), ["settled"]);
    let states = listed.iter().map(|(_, activity)| activity.state());
    assert_eq!(states.min(), Some(State::Failed), "the most urgent");
    let urgent = [
        State::Approval,
        State::Question,
        State::Failed,
        State::Working,
        State::Done,
        State::Idle,
    ];
    assert!(urgent.is_sorted());
}
