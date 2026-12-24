//! HU #30: the summary of what an agent does in a turn, without a window.

use std::path::Path;
use std::time::Duration;

use talo_core::agents::{AgentEvent, AgentTask};
use talo_core::models::MessageStatus;
use talo_core::services::activity::{self, Entry, Kind, Row, State};
use talo_core::services::turns::TurnSnapshot;

const FOLDER: &str = "/proyecto";

fn turn(events: impl IntoIterator<Item = (Option<&'static str>, AgentEvent)>) -> TurnSnapshot {
    let mut turn = TurnSnapshot::new("reply".into());
    for (part, event) in events {
        turn.add(part, &event);
    }
    turn
}

fn text(part: &'static str, text: &str) -> (Option<&'static str>, AgentEvent) {
    (Some(part), AgentEvent::Delta { text: text.into() })
}

/// A tool as the adapters tell it: `subject` is its command, its path or, for others, its title.
fn action(id: &str, kind: &str, subject: &str, state: &str) -> (Option<&'static str>, AgentEvent) {
    let changes = matches!(kind, "edit" | "write" | "create" | "delete");
    let path = (changes || kind == "read").then(|| subject.to_owned());
    let event = AgentEvent::Tool {
        id: id.into(),
        name: "Name".into(),
        state: state.into(),
        action: kind.into(),
        title: subject.into(),
        approved: false,
        files: path
            .iter()
            .filter(|_| changes && state == "completed")
            .cloned()
            .collect(),
        path,
        command: (kind == "command").then(|| subject.to_owned()),
        output: (state != "running").then(|| format!("output of {id}")),
        exit_code: None,
    };
    (None, event)
}

fn ended(mut turn: TurnSnapshot, end: AgentEvent) -> TurnSnapshot {
    turn.add(None, &end);
    turn
}

fn entries(turn: &TurnSnapshot) -> Vec<Entry> {
    activity::entries(turn, Some(Path::new(FOLDER)))
}

/// The rows, the texts and the notes, in order, as they read.
fn lines(turn: &TurnSnapshot) -> Vec<String> {
    entries(turn)
        .into_iter()
        .map(|entry| match entry {
            Entry::Text { text, .. } => format!("“{}”", text.trim()),
            Entry::Note(note) => note,
            Entry::Row(row) => row.line(),
        })
        .collect()
}

fn rows(turn: &TurnSnapshot) -> Vec<Row> {
    entries(turn)
        .into_iter()
        .filter_map(|entry| match entry {
            Entry::Row(row) => Some(row),
            _ => None,
        })
        .collect()
}

#[test]
fn ca1_each_action_has_its_verb_while_it_runs_and_when_it_ends() {
    for (kind, subject, running, done) in [
        (
            "command",
            "cargo test -p talo-core",
            "Running cargo test -p talo-core",
            "Ran cargo test -p talo-core",
        ),
        (
            "read",
            "/proyecto/src/a.rs",
            "Reading src/a.rs",
            "Read src/a.rs",
        ),
        ("edit", "/proyecto/a.rs", "Changing a.rs", "Changed a.rs"),
        ("write", "/proyecto/a.rs", "Changing a.rs", "Changed a.rs"),
        ("tool", "WebSearch", "Using WebSearch", "Used WebSearch"),
        ("search", "grep", "Using grep", "Used grep"),
    ] {
        // OpenCode says `pending` before `running`.
        for state in ["pending", "running"] {
            let started = turn([action("1", kind, subject, state)]);
            assert_eq!(lines(&started), [running]);
            assert_eq!(rows(&started)[0].state, State::Running);
        }
        // The same row, updated.
        let ended = turn([
            action("1", kind, subject, "running"),
            action("1", kind, subject, "completed"),
        ]);
        assert_eq!(lines(&ended), [done]);
        assert_eq!(rows(&ended)[0].state, State::Done);
    }
}

#[test]
fn ca1_a_failed_action_says_failed() {
    let turn = turn([action("1", "command", "cargo test", "error")]);
    assert_eq!(lines(&turn), ["Ran cargo test · failed"]);
    assert_eq!(rows(&turn)[0].state, State::Failed);
}

#[test]
fn ca1_rows_go_between_the_texts_in_the_order_they_happened() {
    let turn = turn([
        text("a", "I look."),
        action("1", "command", "ls", "completed"),
        text("b", "\n\nNow I read."),
        action("2", "read", "/proyecto/a.rs", "running"),
    ]);
    assert_eq!(
        lines(&turn),
        ["“I look.”", "Ran ls", "“Now I read.”", "Reading a.rs"]
    );
}

#[test]
fn ca1_a_block_that_goes_on_or_changes_stays_where_it_was() {
    let mut turn = turn([
        text("a", "one"),
        action("1", "command", "ls", "completed"),
        text("b", " two"),
        text("a", "!"),
    ]);
    assert_eq!(lines(&turn), ["“one!”", "Ran ls", "“two”"]);
    assert_eq!(turn.text(), "one! two");
    let whole = AgentEvent::Rewritten { text: "uno".into() };
    turn.add(Some("a"), &whole);
    assert_eq!(lines(&turn), ["“uno”", "Ran ls", "“two”"]);
}

#[test]
fn ca1_blocks_without_a_row_between_them_are_one_text() {
    let turn = turn([text("a", "one"), text("b", "\n\ntwo")]);
    assert_eq!(lines(&turn), ["“one\n\ntwo”"]);
}

#[test]
fn ca1_an_action_in_progress_when_i_stop_is_stopped() {
    let running = || turn([action("1", "command", "cargo build", "running")]);
    let stopped = ended(running(), AgentEvent::Cancelled);
    assert_eq!(stopped.status, MessageStatus::Interrupted);
    assert_eq!(lines(&stopped), ["Stopped cargo build"]);
    assert_eq!(rows(&stopped)[0].state, State::Stopped);
    // Nor does it go on when the turn fails.
    let message = "lost".to_owned();
    let failed = ended(running(), AgentEvent::Error { message });
    assert_eq!(lines(&failed), ["Stopped cargo build"]);
}

#[test]
fn ca1_a_long_command_shows_its_first_line_only() {
    let turn = turn([action("1", "command", "\ncat <<END\na\nEND", "completed")]);
    assert_eq!(lines(&turn), ["Ran cat <<END …"]);
}

#[test]
fn ca2_actions_of_the_same_kind_in_a_row_are_one() {
    let commands = ["1", "2", "3"].map(|id| action(id, "command", "ls", "completed"));
    assert_eq!(lines(&turn(commands)), ["Ran 3 commands"]);
    let tools = ["1", "2"].map(|id| action(id, "tool", "WebSearch", "completed"));
    assert_eq!(lines(&turn(tools)), ["Used 2 tools"]);
    let changes = [("1", "edit", "/a"), ("2", "write", "/b")]
        .map(|(id, kind, path)| action(id, kind, path, "completed"));
    assert_eq!(lines(&turn(changes)), ["Changed 2 files"]);
    let mixed = [
        action("1", "read", "/a", "completed"),
        action("2", "command", "ls", "completed"),
        action("3", "read", "/b", "completed"),
    ];
    assert_eq!(lines(&turn(mixed)), ["Read /a", "Ran ls", "Read /b"]);
}

/// The example of the issue.
#[test]
fn ca2_a_file_counts_once_and_a_text_starts_another_row() {
    let read = |id, path| action(id, "read", path, "completed");
    let mut turn = turn([
        read("1", "/proyecto/a.rs"),
        read("2", "/proyecto/b.rs"),
        read("3", "/proyecto/./a.rs"),
    ]);
    assert_eq!(lines(&turn), ["Read 2 files"]);
    assert_eq!(rows(&turn)[0].actions, [0, 1, 2]);
    for (part, event) in [text("t", "Now c."), read("4", "/proyecto/c.rs")] {
        turn.add(part, &event);
    }
    assert_eq!(lines(&turn), ["Read 2 files", "“Now c.”", "Read c.rs"]);
}

#[test]
fn ca2_the_same_file_twice_is_one_file() {
    let turn = turn(["1", "2"].map(|id| action(id, "edit", "/proyecto/a.rs", "completed")));
    assert_eq!(lines(&turn), ["Changed 1 file"]);
}

/// Claude sometimes writes only line breaks between two tools.
#[test]
fn ca2_a_blank_text_does_not_split_a_group() {
    let turn = turn([
        action("1", "read", "a.rs", "completed"),
        text("a", "\n\n"),
        action("2", "read", "b.rs", "completed"),
        text("b", "\n\n  \n"),
        text("b", "Read."),
    ]);
    assert_eq!(lines(&turn), ["Read 2 files", "“Read.”"]);
}

#[test]
fn ca2_a_group_says_what_goes_on_and_how_many_failed() {
    let mut turn = turn([
        action("1", "command", "a", "completed"),
        action("2", "command", "b", "error"),
        action("3", "command", "c", "running"),
    ]);
    assert_eq!(lines(&turn), ["Running 3 commands · 1 failed"]);
    let (part, last) = action("3", "command", "c", "completed");
    let mut done = turn.clone();
    done.add(part, &last);
    assert_eq!(lines(&done), ["Ran 3 commands · 1 failed"]);
    assert_eq!(rows(&done)[0].state, State::Failed);
    turn.add(None, &AgentEvent::Cancelled);
    assert_eq!(lines(&turn), ["Ran 3 commands · 1 failed · 1 stopped"]);
}

#[test]
fn ca2_a_status_note_does_not_split_a_group() {
    let thinking = AgentEvent::Status {
        text: "Thinking".into(),
    };
    let turn = turn([
        action("1", "read", "/a", "completed"),
        (None, thinking),
        action("2", "read", "/b", "completed"),
    ]);
    assert_eq!(lines(&turn), ["Read 2 files", "Thinking"]);
}

#[test]
fn ca3_the_detail_has_each_action_whole_with_its_output() {
    let turn = turn([
        action("1", "command", "cat <<END\na\nEND", "completed"),
        action("2", "command", "sleep 9", "running"),
        action("3", "read", "/proyecto/src/a.rs", "error"),
    ]);
    let rows = rows(&turn);
    assert_eq!(rows[0].kind, Kind::Command);
    let details = activity::details(&turn, &rows[0]);
    assert_eq!(details.len(), 2);
    assert_eq!(details[0].title, "cat <<END\na\nEND");
    assert_eq!(details[0].output, Some("output of 1"));
    assert_eq!((details[1].title, details[1].output), ("sleep 9", None));
    let read = activity::details(&turn, &rows[1]);
    assert_eq!(read[0].title, "/proyecto/src/a.rs");
    assert_eq!((read[0].item, read[0].state), (2, State::Failed));
}

#[test]
fn ca3_an_empty_output_is_none() {
    let (part, mut event) = action("1", "command", "true", "completed");
    if let AgentEvent::Tool { output, .. } = &mut event {
        *output = Some("\n".into());
    }
    let turn = turn([(part, event)]);
    assert_eq!(activity::details(&turn, &rows(&turn)[0])[0].output, None);
}

#[test]
fn ca4_times_read_as_in_the_issue() {
    for (seconds, text) in [
        (0, "0s"),
        (45, "45s"),
        (59, "59s"),
        (60, "1m 0s"),
        (130, "2m 10s"),
        (3_599, "59m 59s"),
        (3_900, "1h 5m"),
        (90_000, "25h 0m"),
    ] {
        assert_eq!(activity::duration(Duration::from_secs(seconds)), text);
    }
    assert_eq!(activity::duration(Duration::from_millis(45_999)), "45s");
}

#[test]
fn ca5_the_end_says_how_it_went_how_long_and_what_failed() {
    let took = Duration::from_secs(130);
    let work = || {
        turn([
            action("1", "command", "a", "error"),
            action("2", "read", "/b", "completed"),
        ])
    };
    let message = "lost".to_owned();
    assert_eq!(activity::outcome(&work(), took), None);
    for (end, label) in [
        (AgentEvent::Completed, "Worked for 2m 10s · 1 failed"),
        (AgentEvent::Cancelled, "Stopped after 2m 10s · 1 failed"),
        (
            AgentEvent::Error { message },
            "Failed after 2m 10s · 1 failed",
        ),
    ] {
        let label = Some(label.to_owned());
        assert_eq!(activity::outcome(&ended(work(), end), took), label);
    }
    let fine = turn([action("1", "command", "a", "completed")]);
    assert_eq!(
        activity::outcome(&ended(fine, AgentEvent::Completed), took).unwrap(),
        "Worked for 2m 10s"
    );
}

#[test]
fn ca5_a_turn_without_tools_says_nothing_at_its_end() {
    let status = AgentEvent::Status {
        text: "Thinking".into(),
    };
    let turn = ended(
        turn([text("a", "Hi"), (None, status)]),
        AgentEvent::Completed,
    );
    assert_eq!(activity::outcome(&turn, Duration::ZERO), None);
}

#[test]
fn ca5_only_the_last_text_is_left_when_it_folds() {
    let status = |text: &str| (None, AgentEvent::Status { text: text.into() });
    let work = |id| action(id, "command", "ls", "completed");
    let left = |turn: TurnSnapshot| {
        let entries = entries(&turn);
        let left = activity::last_text(&entries);
        let texts: Vec<String> = entries[left]
            .iter()
            .map(|entry| match entry {
                Entry::Text { text, .. } => text.clone(),
                Entry::Note(note) => note.clone(),
                Entry::Row(row) => panic!("{row:?}"),
            })
            .collect();
        texts
    };
    assert_eq!(
        left(turn([text("a", "one"), work("1"), text("b", "two")])),
        ["two"]
    );
    // The work after it folds too.
    assert_eq!(
        left(turn([
            text("a", "one"),
            work("1"),
            text("b", "two"),
            work("2")
        ])),
        ["two"]
    );
    assert!(left(turn([work("1")])).is_empty());
    // A note in the middle of the answer does not hide its beginning.
    let answer = turn([
        work("1"),
        status("Thinking"),
        text("a", "one"),
        status("Waiting"),
        text("b", "two"),
    ]);
    assert_eq!(left(answer), ["one", "Waiting", "two"]);
}

fn tasks(states: &[(&str, &str)]) -> (Option<&'static str>, AgentEvent) {
    let tasks = states
        .iter()
        .enumerate()
        .map(|(id, (label, state))| AgentTask {
            id: id.to_string(),
            label: (*label).into(),
            state: (*state).into(),
        })
        .collect();
    (None, AgentEvent::Tasks { tasks })
}

#[test]
fn ca6_the_tasks_are_one_row_updated_in_its_place() {
    let turn = turn([
        tasks(&[("a", "active"), ("b", "pending")]),
        text("t", "Going on."),
        action("1", "command", "ls", "completed"),
        tasks(&[
            ("a", "completed"),
            ("b", "completed"),
            ("c", "active"),
            ("d", "pending"),
            ("e", "cancelled"),
        ]),
    ]);
    assert_eq!(lines(&turn), ["Tasks 2/5 · c", "“Going on.”", "Ran ls"]);
    let row = &rows(&turn)[0];
    assert_eq!(row.kind, Kind::Tasks);
    let states: Vec<_> = activity::details(&turn, row)
        .into_iter()
        .map(|detail| (detail.title, detail.output.unwrap()))
        .collect();
    assert_eq!(
        states,
        [
            ("a", "Completed"),
            ("b", "Completed"),
            ("c", "In progress"),
            ("d", "Pending"),
            ("e", "Cancelled")
        ]
    );
}

#[test]
fn ca6_without_a_task_in_progress_only_the_count_shows() {
    let done = turn([tasks(&[("a", "completed")])]);
    assert_eq!(lines(&done), ["Tasks 1/1"]);
    // They were all deleted.
    assert!(lines(&turn([tasks(&[])])).is_empty());
}

/// The example of the issue, and what else counts.
#[test]
fn ca7_the_changed_files_are_the_ones_that_were_changed_once_each() {
    let work = turn([
        action("1", "edit", "/proyecto/src/lib.rs", "completed"),
        action("2", "edit", "/proyecto/README.md", "error"),
    ]);
    let changed = |turn: &TurnSnapshot| activity::changed(turn, Some(Path::new(FOLDER)));
    assert!(changed(&work).is_empty(), "it has not ended");
    let work = ended(work, AgentEvent::Completed);
    assert_eq!(changed(&work), ["src/lib.rs"]);
    assert_eq!(activity::changed_label(1), "Changed 1 file");

    let files = vec!["src/lib.rs".to_owned(), "/proyecto-2/a.rs".into()];
    let work = turn([
        action("1", "write", "/proyecto/src/lib.rs", "completed"),
        action("2", "edit", "/etc/hosts", "completed"),
        action("3", "read", "/proyecto/b.rs", "completed"),
        (None, AgentEvent::FilesChanged { files }),
        action("4", "edit", "/proyecto/../fuera.rs", "completed"),
    ]);
    let work = ended(work, AgentEvent::Cancelled);
    assert_eq!(
        changed(&work),
        [
            "src/lib.rs",
            "/etc/hosts",
            "/proyecto-2/a.rs",
            "/proyecto/../fuera.rs"
        ]
    );
    assert_eq!(activity::changed_label(2), "Changed 2 files");
}

#[test]
fn ca8_each_subagent_has_its_row_with_its_state() {
    let agents = |state| {
        turn([
            action("1", "subagent", "Review the tests", "completed"),
            action("2", "subagent", "Review the docs", state),
        ])
    };
    for (state, last) in [
        ("running", "Review the docs · Running"),
        ("completed", "Review the docs · Done"),
        ("error", "Review the docs · Failed"),
    ] {
        assert_eq!(lines(&agents(state)), ["Review the tests · Done", last]);
    }
    let stopped = ended(agents("running"), AgentEvent::Cancelled);
    assert_eq!(lines(&stopped)[1], "Review the docs · Stopped");
    let failed = ended(agents("error"), AgentEvent::Completed);
    let outcome = activity::outcome(&failed, Duration::from_secs(45));
    assert_eq!(outcome.unwrap(), "Worked for 45s · 1 failed");
}

fn answered(question: &str, answer: Option<&str>) -> (Option<&'static str>, AgentEvent) {
    let event = AgentEvent::Answered {
        id: "q".into(),
        question: question.into(),
        answer: answer.map(str::to_owned),
    };
    (None, event)
}

#[test]
fn hu31_ca8_what_i_declined_says_it_and_is_not_a_failure() {
    let declined = turn([
        action("1", "command", "touch a.txt", "running"),
        action("1", "command", "touch a.txt", "declined"),
    ]);
    assert_eq!(lines(&declined), ["Declined · touch a.txt"]);
    assert_eq!(rows(&declined)[0].state, State::Declined);
    let ended = ended(declined, AgentEvent::Completed);
    let took = Duration::from_secs(12);
    assert_eq!(activity::outcome(&ended, took).unwrap(), "Worked for 12s");

    // It is not one of the commands that ran, nor does it hide one that failed.
    let mixed = turn([
        action("1", "command", "ls", "completed"),
        action("2", "command", "pwd", "error"),
        action("3", "command", "touch a.txt", "declined"),
        action("4", "command", "rm a.txt", "declined"),
        action("5", "command", "id", "completed"),
        action("6", "edit", "/proyecto/a.rs", "declined"),
    ]);
    assert_eq!(
        lines(&mixed),
        [
            "Ran 2 commands · 1 failed",
            "Declined · touch a.txt",
            "Declined · rm a.txt",
            "Ran id",
            "Declined · a.rs",
        ]
    );
}

#[test]
fn hu31_ca8_a_question_leaves_its_answer() {
    let long = "a long answer ".repeat(10);
    let turn = turn([
        answered("Which database should I use?", Some("PostgreSQL")),
        answered("Which\nchecks?", None),
        answered("Why?", Some(&long)),
    ]);
    let long = long.trim();
    assert_eq!(
        lines(&turn),
        [
            "Answered · Which database should I use? · PostgreSQL".to_owned(),
            "Skipped · Which …".to_owned(),
            format!("Answered · Why? · {long}"),
        ]
    );
    let rows = rows(&turn);
    // A short answer is always seen whole; a long one does not hide its question.
    assert_eq!([&*rows[0].note, &*rows[2].note], ["· PostgreSQL", ""]);
    let details: Vec<_> = rows
        .iter()
        .flat_map(|row| activity::details(&turn, row))
        .map(|detail| (detail.title, detail.output.unwrap().trim()))
        .collect();
    assert_eq!(
        details,
        [
            ("Which database should I use?", "PostgreSQL"),
            ("Which\nchecks?", "Skipped"),
            ("Why?", long),
        ]
    );
    let ended = ended(turn, AgentEvent::Completed);
    let took = Duration::from_secs(5);
    assert_eq!(activity::outcome(&ended, took).unwrap(), "Worked for 5s");
}
