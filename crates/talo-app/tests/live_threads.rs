//! HU #28 CA1–CA5: several replies at once, seen from another thread, against talo-core's fake
//! `claude`, first on `PATH`. Every order of arrival is forced by holding tasks and messages back.

mod common;

use std::time::{Duration, SystemTime};

use common::claude::{chats, finish, open, outputs, pull_until, send, start};
use common::run;
use talo_app::{App, Message};
use talo_core::agents::AgentEvent;
use talo_core::models::{Message as ChatMessage, MessageRole, MessageStatus};
use talo_core::services::agent::AgentNotification;
use talo_core::services::turns::{ThreadSnapshot, TurnItem, TurnSnapshot};

fn reply(app: &App) -> String {
    let last = app.chat().unwrap().messages.last();
    last.map(|message| message.content.clone())
        .unwrap_or_default()
}

#[tokio::test]
async fn ca1_a_thread_left_while_it_replies_shows_everything_on_return_and_goes_on() {
    let (_dir, mut app, ids) = chats(&["A", "B"]).await;
    open(&mut app, &ids[0]).await;
    let mut sending = start(&mut app, "pide permiso");
    // The first text arrives with A open, the rest and the tool with B open.
    for message in pull_until(&mut sending, |text| text.contains("Delta")).await {
        let _ = app.update(message);
    }
    assert_eq!(reply(&app), "Voy a ");
    open(&mut app, &ids[1]).await;
    assert!(app.chat().unwrap().messages.is_empty());
    assert!(!app.is_running());
    for message in pull_until(&mut sending, |text| text.contains("Approval")).await {
        let _ = app.update(message);
    }
    // Nothing of A shows in B.
    assert!(app.chat().unwrap().messages.is_empty());
    assert!(app.activity().is_empty());

    open(&mut app, &ids[0]).await;

    assert!(app.is_running());
    assert_eq!(reply(&app), "Voy a probar.");
    assert_eq!(app.chat().unwrap().messages[0].content, "pide permiso");
    let line = "Running touch a.txt && echo ok";
    assert_eq!(app.activity(), [line]);
    let approval = app.approvals(&ids[0])[0].clone();

    // It goes on arriving.
    let answer = Message::Respond {
        conversation_id: ids[0].clone(),
        request_id: approval.id,
        allow: true,
    };
    send(&mut app, answer).await;
    for message in pull_until(&mut sending, |text| text.contains("permitido")).await {
        let _ = app.update(message);
    }
    assert!(app.is_running());
    assert_eq!(reply(&app), "Voy a probar.\n\npermitido");
    assert_eq!(app.activity(), ["Ran touch a.txt && echo ok"]);
    finish(&mut app, sending).await;
    assert_eq!(reply(&app), "Voy a probar.\n\npermitido");
    assert!(!app.is_running());
}

#[tokio::test]
async fn ca1_a_thread_reopened_before_its_agent_starts_shows_what_i_sent() {
    let (_dir, mut app, ids) = chats(&["A", "B"]).await;
    open(&mut app, &ids[0]).await;
    // Not polled yet: nothing is saved.
    let sending = start(&mut app, "hola");
    open(&mut app, &ids[1]).await;
    open(&mut app, &ids[0]).await;

    let shown: Vec<&str> = app
        .chat()
        .unwrap()
        .messages
        .iter()
        .map(|m| m.content.as_str())
        .collect();
    assert_eq!(shown, ["hola", ""]);
    finish(&mut app, sending).await;
    assert_eq!(app.chat().unwrap().messages.len(), 2);
    assert_eq!(reply(&app), "Hola mundo");
}

#[tokio::test]
async fn ca4_an_error_in_the_background_waits_in_its_thread_until_the_next_message() {
    let (_dir, mut app, ids) = chats(&["A", "B"]).await;
    open(&mut app, &ids[0]).await;
    let sending = start(&mut app, "muere");
    open(&mut app, &ids[1]).await;
    finish(&mut app, sending).await;
    assert_eq!(app.chat().unwrap().error, None, "it is not B's error");

    let error =
        "Could not send the message: Claude Code ended early (exit status: 3): se rompió algo";
    // It stays however often I come and go, also through the empty thread.
    for leave in [Message::Open(ids[1].clone()), Message::NewConversation] {
        open(&mut app, &ids[0]).await;
        assert_eq!(app.chat().unwrap().error.as_deref(), Some(error));
        assert_eq!(app.composer_text().trim_end(), "muere");
        assert!(app.can_send());
        // The failed turn is there too.
        assert_eq!(app.chat().unwrap().messages.len(), 2);
        send(&mut app, leave).await;
    }
    open(&mut app, &ids[0]).await;
    // Clicking the open thread again does not clear it either.
    open(&mut app, &ids[0]).await;
    assert_eq!(app.chat().unwrap().error.as_deref(), Some(error));

    let _ = app.update(Message::Edit(iced::widget::text_editor::Action::SelectAll));
    let sending = start(&mut app, "hola");
    assert_eq!(app.chat().unwrap().error, None);
    finish(&mut app, sending).await;
    open(&mut app, &ids[1]).await;
    open(&mut app, &ids[0]).await;
    assert_eq!(app.chat().unwrap().error, None);
    assert_eq!(reply(&app), "Hola mundo");
}

#[tokio::test]
async fn ca4_what_i_typed_meanwhile_is_not_replaced_by_the_text_that_failed() {
    let (_dir, mut app, ids) = chats(&["A", "B"]).await;
    open(&mut app, &ids[0]).await;
    let sending = start(&mut app, "muere");
    common::claude::type_text(&mut app, "otra cosa");
    open(&mut app, &ids[1]).await;
    finish(&mut app, sending).await;
    open(&mut app, &ids[0]).await;

    assert!(app.chat().unwrap().error.is_some());
    assert_eq!(app.composer_text().trim_end(), "otra cosa");
}

/// The load that `Finished` starts can end before an older one: the older one changes nothing.
#[tokio::test]
async fn ca2_a_load_older_than_the_end_of_the_reply_does_not_bring_it_back() {
    let (_dir, mut app, ids) = chats(&["A", "B"]).await;
    open(&mut app, &ids[0]).await;
    let mut sending = start(&mut app, "hola");
    for message in pull_until(&mut sending, |text| text.contains("Delta")).await {
        let _ = app.update(message);
    }
    let mut old: Vec<Message> = Vec::new();
    let mut load = outputs(app.update(Message::Open(ids[0].clone())));
    while let Some(message) = iced::futures::StreamExt::next(&mut load).await {
        old.push(message);
    }
    finish(&mut app, sending).await;
    assert_eq!(reply(&app), "Hola mundo");

    for message in old {
        let task = app.update(message);
        run(&mut app, task).await;
    }

    assert_eq!(reply(&app), "Hola mundo");
    assert_eq!(
        app.chat().unwrap().messages[1].status,
        MessageStatus::Completed
    );
    assert!(app.can_send());
}

/// Event `number` of reply `message` of `thread`.
fn event(thread: &str, message: &str, number: u64, event: AgentEvent) -> Message {
    Message::Agent(AgentNotification {
        conversation_id: thread.into(),
        message_id: message.into(),
        number,
        part_id: None,
        event,
    })
}

fn delta(text: &str) -> AgentEvent {
    AgentEvent::Delta { text: text.into() }
}

fn status(text: &str) -> AgentEvent {
    AgentEvent::Status { text: text.into() }
}

/// `thread` loaded while reply `r2` runs: it says `text`, up to event `last_event`.
fn loaded(thread: &str, text: &str, last_event: u64, activity: &[AgentEvent]) -> Message {
    let message = |sequence, role, content: &str, status| ChatMessage {
        id: format!("r{sequence}"),
        conversation_id: thread.into(),
        sequence,
        role,
        content: content.into(),
        status,
        model_id: None,
        created_at: String::new(),
        updated_at: String::new(),
    };
    Message::MessagesLoaded {
        conversation_id: thread.into(),
        result: Ok(ThreadSnapshot {
            messages: vec![
                message(1, MessageRole::User, "saluda", MessageStatus::Completed),
                message(2, MessageRole::Assistant, text, MessageStatus::Streaming),
            ],
            last_event,
            turns: vec![TurnSnapshot {
                message_id: "r2".into(),
                status: MessageStatus::Streaming,
                items: std::iter::once(TurnItem::Text {
                    part_id: None,
                    text: text.into(),
                })
                .chain(activity.iter().cloned().map(TurnItem::Event))
                .collect(),
                requests: Vec::new(),
                took: None,
                not_saved: None,
                model: None,
            }],
            ..ThreadSnapshot::default()
        }),
    }
}

/// The example of the issue, with the history and the events in every order.
#[tokio::test]
async fn ca2_each_fragment_shows_once_whatever_arrives_first() {
    let (_dir, mut app, ids) = chats(&["A"]).await;
    let a = ids[0].as_str();
    let steps = || {
        [
            loaded(a, "Hola", 3, &[status("uno")]),
            event(a, "r2", 3, delta("la")),
            event(a, "r2", 4, delta(" mundo")),
            event(a, "r2", 5, status("dos")),
        ]
    };
    let orders = [
        [0, 1, 2, 3],
        [1, 0, 2, 3],
        [1, 2, 0, 3],
        [1, 2, 3, 0],
        // The events too: an early one waits for the one before it.
        [3, 2, 1, 0],
        [0, 3, 2, 1],
    ];
    for order in orders {
        // Opened afresh; its own load has not ended.
        let _ = app.update(Message::NewConversation);
        let _load = app.update(Message::Open(a.into()));
        let steps = steps();
        for step in order {
            let _ = app.update(steps[step].clone());
        }
        assert_eq!(reply(&app), "Hola mundo", "{order:?}");
        assert_eq!(app.activity(), ["uno", "dos"], "{order:?}");
        // Again, all of them: nothing changes.
        for step in order {
            let _ = app.update(steps[step].clone());
        }
        assert_eq!(reply(&app), "Hola mundo", "{order:?}");
        assert_eq!(app.activity(), ["uno", "dos"], "{order:?}");
    }
}

/// The same with a real run: the history is read when the agent already said everything, and its
/// events come after it; or it is read first, and shown after them.
#[tokio::test]
async fn ca2_a_real_run_shows_once_with_the_history_before_and_after_its_events() {
    for history_first in [true, false] {
        let (_dir, mut app, ids) = chats(&["A", "B"]).await;
        open(&mut app, &ids[0]).await;
        let mut sending = start(&mut app, "pide permiso");
        let first = pull_until(&mut sending, |text| text.contains("Delta")).await;
        for message in first {
            let _ = app.update(message);
        }
        open(&mut app, &ids[1]).await;
        if history_first {
            // Told by the agent, not given to the app yet.
            let rest = pull_until(&mut sending, |text| text.contains("Approval")).await;
            open(&mut app, &ids[0]).await;
            assert_eq!(reply(&app), "Voy a probar.");
            assert_eq!(app.approvals(&ids[0]).len(), 1);
            for message in rest {
                let _ = app.update(message);
            }
        } else {
            let mut load = outputs(app.update(Message::Open(ids[0].clone())));
            let mut history = Vec::new();
            while let Some(message) = iced::futures::StreamExt::next(&mut load).await {
                history.push(message);
            }
            let rest = pull_until(&mut sending, |text| text.contains("Approval")).await;
            for message in rest.into_iter().chain(history) {
                let _ = app.update(message);
            }
        }
        assert_eq!(reply(&app), "Voy a probar.", "{history_first}");
        assert_eq!(app.approvals(&ids[0]).len(), 1, "{history_first}");
        let line = "Running touch a.txt && echo ok";
        assert_eq!(app.activity(), [line], "{history_first}");
        let stop = app.update(Message::Stop);
        run(&mut app, stop).await;
        finish(&mut app, sending).await;
        assert_eq!(reply(&app), "Voy a probar.");
    }
}

#[tokio::test]
async fn ca3_an_event_of_an_earlier_reply_does_not_change_the_new_one() {
    let (_dir, mut app, ids) = chats(&["A"]).await;
    let a = ids[0].as_str();
    let _load = app.update(Message::Open(a.into()));
    let _ = app.update(loaded(a, "Hola", 3, &[]));
    let late = [
        delta(" tarde"),
        AgentEvent::Rewritten {
            text: "otro".into(),
        },
        status("tarde"),
        AgentEvent::Approval {
            id: "x".into(),
            title: "Run this command?".into(),
            detail: "ls".into(),
            subagent: None,
        },
        AgentEvent::Error {
            message: "tarde".into(),
        },
    ];
    // With a number already seen, and with a new one.
    for number in [2, 4] {
        for (index, late) in late.iter().enumerate() {
            let number = if number == 2 {
                2
            } else {
                number + index as u64
            };
            let _ = app.update(event(a, "r0", number, late.clone()));
        }
        assert_eq!(reply(&app), "Hola");
        assert!(app.activity().is_empty());
        assert!(app.approvals(a).is_empty());
    }
    // An earlier reply does not start again.
    let _ = app.update(event(a, "r0", 1, AgentEvent::Started));
    // The new one goes on.
    let _ = app.update(event(a, "r2", 9, delta(" mundo")));
    assert_eq!(reply(&app), "Hola mundo");
}

/// After sending, until the new reply starts, late events have nothing to change either.
#[tokio::test]
async fn ca3_a_late_event_does_not_fill_the_reply_that_did_not_start() {
    let (_dir, mut app, ids) = chats(&["A"]).await;
    open(&mut app, &ids[0]).await;
    let sending = start(&mut app, "hola");
    finish(&mut app, sending).await;
    let last = app.chat().unwrap().messages.last().unwrap().id.clone();
    let number = app.chat().unwrap().last_event();
    let sending = start(&mut app, "hola");
    assert_eq!(reply(&app), "");

    let _ = app.update(event(&ids[0], &last, number, delta("tarde")));

    assert_eq!(reply(&app), "");
    finish(&mut app, sending).await;
    assert_eq!(reply(&app), "Hola mundo");
    assert_eq!(app.chat().unwrap().messages.len(), 4);
}

#[tokio::test]
async fn ca5_a_thread_that_waits_for_an_approval_is_not_a_failed_one() {
    let (_dir, mut app, ids) = chats(&["A", "B"]).await;
    open(&mut app, &ids[0]).await;
    let mut sending = start(&mut app, "pide permiso");
    for message in pull_until(&mut sending, |text| text.contains("Approval")).await {
        let _ = app.update(message);
    }
    // Another whole turn meanwhile.
    open(&mut app, &ids[1]).await;
    let other = start(&mut app, "hola");
    finish(&mut app, other).await;
    open(&mut app, &ids[0]).await;

    assert!(app.is_running());
    assert_eq!(app.chat().unwrap().error, None);
    assert_eq!(app.approvals(&ids[0]).len(), 1);
    let stop = app.update(Message::Stop);
    run(&mut app, stop).await;
    finish(&mut app, sending).await;
}

fn not_loaded(thread: &str) -> Message {
    Message::MessagesLoaded {
        conversation_id: thread.to_owned(),
        result: Err("Could not load the messages: disk".into()),
    }
}

fn failed(thread: &str) -> Message {
    Message::Finished {
        conversation_id: thread.to_owned(),
        error: Some("boom".into()),
    }
}

/// The history fails to load while the reply runs, and then the reply fails: the next history,
/// that does load, clears only the first error.
#[tokio::test]
async fn ca4_an_error_after_a_failed_load_stays_until_the_next_message() {
    for open_meanwhile in [true, false] {
        let (_dir, mut app, ids) = chats(&["A", "B"]).await;
        open(&mut app, &ids[0]).await;
        let _sending = start(&mut app, "hola");
        if !open_meanwhile {
            open(&mut app, &ids[1]).await;
        }
        let _ = app.update(not_loaded(&ids[0]));
        send(&mut app, failed(&ids[0])).await;
        if !open_meanwhile {
            open(&mut app, &ids[0]).await;
        }
        assert_eq!(
            app.chat().unwrap().error.as_deref(),
            Some("Could not send the message: boom"),
            "open: {open_meanwhile}"
        );
    }
}

/// An answer that fails says less than the reply that failed, and more than a failed load.
#[tokio::test]
async fn ca4_an_answer_that_fails_late_does_not_replace_the_error_of_the_reply() {
    let (_dir, mut app, ids) = chats(&["A"]).await;
    open(&mut app, &ids[0]).await;
    let unanswered = || Message::Responded {
        conversation_id: ids[0].clone(),
        request_id: "gone".into(),
        error: Some("gone".into()),
    };
    let _ = app.update(not_loaded(&ids[0]));
    let _ = app.update(unanswered());
    let answer = "The answer did not reach the agent: gone";
    assert_eq!(app.chat().unwrap().error.as_deref(), Some(answer));

    let _sending = start(&mut app, "hola");
    send(&mut app, failed(&ids[0])).await;
    let _ = app.update(unanswered());
    assert_eq!(
        app.chat().unwrap().error.as_deref(),
        Some("Could not send the message: boom")
    );
}

/// The time of a run counts from when it was sent, open or not, and stops with it.
#[tokio::test]
async fn a_run_has_its_time_until_it_ends_and_then_nothing_ticks() {
    let (_dir, mut app, ids) = chats(&["A", "B"]).await;
    assert!(!app.ticks());
    open(&mut app, &ids[0]).await;
    let sending = start(&mut app, "hola");
    assert!(app.ticks());
    assert_eq!(app.elapsed(&ids[0]), Some(Duration::ZERO));
    open(&mut app, &ids[1]).await;
    let _ = app.update(Message::Tick(SystemTime::now() + Duration::from_secs(130)));
    assert!(app.elapsed(&ids[0]).unwrap() >= Duration::from_secs(130));
    assert_eq!(app.elapsed(&ids[1]), None);
    // A clock set back gives no time, not an error.
    let _ = app.update(Message::Tick(SystemTime::UNIX_EPOCH));
    assert_eq!(app.elapsed(&ids[0]), Some(Duration::ZERO));
    finish(&mut app, sending).await;
    assert_eq!(app.elapsed(&ids[0]), None);
    assert!(!app.ticks());
}
