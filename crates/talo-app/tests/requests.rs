//! HU #31: approving, declining and answering in the thread, in a window without a screen
//! (`common/window.rs`), against talo-core's fake `claude`, first on `PATH`.

mod common;

use common::claude::{chats, fake, finish, open, pull_until, start};
use common::window::Window;
use iced::Size;
use iced::keyboard;
use iced::futures::StreamExt;
use iced::futures::stream::BoxStream;
use iced::widget::text_editor::Action;
use talo_app::requests::EXPIRED;
use talo_app::{ANSWER_PAUSE, Message};
use talo_core::agents::{AgentEvent, Question, QuestionOption};
use talo_core::services::agent::AgentNotification;
use tempfile::TempDir;

const SIZE: Size = Size::new(1200.0, 800.0);
/// The agent of one test at a time dies: the file that tells it to is the same.
static DEATH: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
const DATABASE: &str = "Which database should I use?";

struct Thread {
    _dir: TempDir,
    window: Window,
    ids: Vec<String>,
    run: BoxStream<'static, Message>,
}

/// Thread `A`, open, whose agent asks something after `prompt`.
async fn asked(prompt: &str) -> Thread {
    let (dir, mut app, ids) = chats(&["A", "B"]).await;
    open(&mut app, &ids[0]).await;
    let run = start(&mut app, prompt);
    let mut thread = Thread {
        _dir: dir,
        window: Window::open(app, SIZE).await,
        ids,
        run,
    };
    thread.until_asked().await;
    thread
}

impl Thread {
    async fn until_asked(&mut self) {
        let asks = |text: &str| text.contains("event: Question") || text.contains("event: Approval");
        let mut messages = Vec::new();
        while !messages.last().is_some_and(|last| asks(&format!("{last:?}"))) {
            messages.push(self.window.next(&mut self.run).await.expect("the run has not ended"));
        }
        for message in messages {
            self.window.send(message).await;
        }
    }

    async fn end(&mut self) {
        while let Some(message) = self.window.next(&mut self.run).await {
            self.window.send(message).await;
        }
    }

    fn sees(&mut self, text: &str) -> bool {
        self.window.visible(text).is_some()
    }

    /// Clicks `Send answer`; whether it was sent.
    async fn sends(&mut self) -> bool {
        self.window.press("Send answer").await;
        self.window.app.questions(&self.ids[0]).is_empty()
    }

    fn reply(&self) -> &str {
        &self.window.app.chat().unwrap().messages.last().unwrap().content
    }

    fn error(&self) -> Option<&str> {
        self.window.app.chat().unwrap().error.as_deref()
    }
}

#[tokio::test]
async fn ca1_ca2_ca8_one_option_is_chosen_and_the_turn_goes_on() {
    let mut thread = asked("pregunta").await;
    for text in [
        DATABASE,
        "SQLite",
        "One file.",
        "PostgreSQL",
        "A server.",
        "Other",
        "Skip",
    ] {
        assert!(thread.sees(text), "{text}");
    }
    let row = &thread.window.app.threads().active[0];
    assert_eq!((&*row.label, row.detail.as_deref()), ("Question", Some(DATABASE)));
    assert!(!thread.sends().await, "nothing is chosen");

    thread.window.press("SQLite").await;
    // It takes the place of the first one.
    thread.window.press("PostgreSQL").await;
    assert!(thread.sends().await);

    assert!(!thread.sees("Send answer"));
    assert_eq!(thread.window.app.threads().working.len(), 1);
    thread.end().await;
    assert_eq!(thread.reply(), "respondida");
    assert_eq!(
        thread.window.app.activity(),
        ["Answered · Which database should I use? · PostgreSQL"]
    );
    assert!(thread.sees("Worked for 0s") || thread.sees("Worked for 1s"));
}

#[tokio::test]
async fn ca1_a_blank_other_is_no_answer() {
    let mut thread = asked("pregunta").await;
    thread.window.press("Other").await;
    // It has the focus already.
    thread.window.write("   ").await;
    assert!(!thread.sends().await);
    // The option takes its place, and back: what was written is still there.
    thread.window.press("SQLite").await;
    thread.window.press("Other").await;
    assert!(!thread.sends().await, "one option at most");
    // A click on it again goes back to its field.
    thread.window.press("Other").await;
    thread.window.write("a file").await;
    assert!(thread.sends().await);
    thread.end().await;
    assert_eq!(
        thread.window.app.activity(),
        [format!("Answered · {DATABASE} · a file")]
    );
}

/// Cmd+B in the field of `Other` is the sidebar's, and writes nothing.
#[tokio::test]
async fn ca1_the_shortcuts_work_in_the_field_of_other() {
    let mut thread = asked("pregunta").await;
    thread.window.press("Other").await;
    let hidden = thread.window.visible("Settings").is_none();
    thread
        .window
        .key(keyboard::Event::KeyPressed {
            key: keyboard::Key::Character("b".into()),
            modified_key: keyboard::Key::Character("b".into()),
            physical_key: keyboard::key::Physical::Code(keyboard::key::Code::KeyB),
            location: keyboard::Location::Standard,
            modifiers: keyboard::Modifiers::COMMAND,
            text: Some("b".into()),
            repeat: false,
        })
        .await;
    assert_ne!(thread.window.visible("Settings").is_none(), hidden);
    assert!(!thread.sends().await, "nothing was written");
    thread.window.send(Message::Stop).await;
    thread.end().await;
}

#[tokio::test]
async fn ca2_every_question_has_its_answer_and_one_can_have_several() {
    let mut thread = asked("varias").await;
    thread.window.press("PostgreSQL").await;
    assert!(!thread.sends().await, "the other question has none");
    for option in ["Build", "Lint", "Test", "Test"] {
        thread.window.press(option).await;
    }
    assert!(thread.sends().await);
    thread.end().await;
    assert_eq!(
        thread.window.app.activity(),
        [
            "Answered · Which database should I use? · PostgreSQL",
            "Answered · Which checks? · Lint, Build",
        ]
    );
}

#[tokio::test]
async fn ca3_skip_goes_on_without_an_answer() {
    let mut thread = asked("pregunta").await;
    thread.window.press("SQLite").await;
    thread.window.press("Skip").await;
    assert!(!thread.sees("Skip"));
    thread.end().await;
    assert_eq!(thread.reply(), "omitida");
    assert_eq!(thread.window.app.activity(), [format!("Skipped · {DATABASE}")]);
}

#[tokio::test]
async fn ca4_the_card_says_which_subagent_asks() {
    let mut thread = asked("encarga").await;
    for text in ["Run this command?", "From subagent: Review the tests", "cargo test"] {
        assert!(thread.sees(text), "{text}");
    }
    let row = &thread.window.app.threads().active[0];
    assert_eq!((&*row.label, row.detail.as_deref()), ("Approval", Some("cargo test")));
    thread.window.press("Approve").await;
    thread.until_asked().await;
    // One that nobody announced.
    assert!(thread.sees("From a subagent"));
    tokio::time::sleep(ANSWER_PAUSE).await;
    thread.window.press("Decline").await;
    // One that does not say who makes it.
    thread.until_asked().await;
    assert!(thread.sees("Run this command?") && !thread.sees("From a subagent"));
    tokio::time::sleep(ANSWER_PAUSE).await;
    thread.window.press("Decline").await;
    thread.end().await;

    // The agent itself says nothing of who it is.
    let mut thread = asked("permiso").await;
    assert!(thread.sees("Run this command?"));
    assert!(!thread.sees("From a subagent"));
    thread.window.send(Message::Stop).await;
    thread.end().await;
}

#[tokio::test]
async fn ca5_what_waits_is_there_once_when_the_thread_is_built_again() {
    let mut thread = asked("pregunta").await;
    let (a, b) = (thread.ids[0].clone(), thread.ids[1].clone());
    thread.window.press("PostgreSQL").await;
    thread.window.send(Message::Open(b)).await;
    assert!(!thread.sees("SQLite"));
    thread.window.send(Message::Open(a.clone())).await;
    assert_eq!(thread.window.app.questions(&a).len(), 1);
    assert_eq!(thread.window.app.approvals(&a).len(), 0);
    assert!(thread.sees(DATABASE));
    // With what was chosen. Its answer is in, and what the core says next is not read yet.
    assert!(thread.sends().await);
    thread.window.send(Message::Open(a.clone())).await;
    assert!(thread.window.app.questions(&a).is_empty());
    assert!(!thread.sees("Send answer"));
    thread.end().await;
    assert!(thread.window.app.questions(&a).is_empty());
}

#[tokio::test]
async fn ca6_a_request_expires_when_the_agent_dies_but_not_when_i_stop() {
    let _alone = DEATH.lock().await;
    let mut thread = asked("cae").await;
    assert!(thread.sees("Approve"));
    std::fs::write(fake().join("die"), "").unwrap();
    thread.end().await;

    for text in [EXPIRED, "Run this command?", "touch a.txt"] {
        assert!(thread.sees(text), "{text}");
    }
    assert!(!thread.sees("Approve") && !thread.sees("Decline"));
    let id = thread.ids[0].clone();
    assert!(thread.window.app.approvals(&id).is_empty());
    assert_eq!(thread.window.app.threads().active[0].label, "Failed");
    // Also when it is built again.
    let other = thread.ids[1].clone();
    thread.window.send(Message::Open(other)).await;
    assert!(!thread.sees(EXPIRED));
    thread.window.send(Message::Open(id)).await;
    assert!(thread.sees(EXPIRED));

    // Until the next message, even if that one never gets to the agent.
    thread.run = start(&mut thread.window.app, "no\0no");
    thread.end().await;
    assert!(thread.error().is_some());
    assert!(!thread.sees(EXPIRED));
    let (id, other) = (thread.ids[0].clone(), thread.ids[1].clone());
    thread.window.send(Message::Open(other)).await;
    thread.window.send(Message::Open(id)).await;
    assert!(!thread.sees(EXPIRED));
    // It was given back to the field.
    let _ = thread.window.app.update(Message::Edit(Action::SelectAll));
    thread.run = start(&mut thread.window.app, "pregunta");
    thread.window.send(Message::FlushMarkdown).await;
    assert!(!thread.sees(EXPIRED));
    thread.until_asked().await;
    thread.window.send(Message::Stop).await;
    thread.end().await;
    assert!(!thread.sees(DATABASE) && !thread.sees(EXPIRED));
    assert_eq!(thread.error(), None);
}

/// The end of the turn replaces the error of the answer, so the card says it.
#[tokio::test]
async fn ca6_ca7_an_approval_that_was_lost_shows_as_expired() {
    let _alone = DEATH.lock().await;
    let mut thread = asked("cae").await;
    std::fs::write(fake().join("die"), "").unwrap();
    // The agent is dead, and the window has not read it yet.
    let ended = pull_until(&mut thread.run, |text| text.contains("event: Error")).await;
    assert!(thread.sees("Approve"));
    thread.window.press("Approve").await;
    let error = thread.error().unwrap_or_default();
    assert!(error.starts_with("The answer did not reach the agent: "), "{error}");
    assert!(!thread.sees("Approve"));

    for message in ended {
        thread.window.send(message).await;
    }
    thread.end().await;
    assert!(thread.sees(EXPIRED) && thread.sees("touch a.txt"));
    assert!(!thread.sees("Approve"));
}

#[tokio::test]
async fn ca6_an_expired_question_cannot_be_changed() {
    let mut thread = asked("pregunta").await;
    let id = thread.ids[0].clone();
    thread.window.press("PostgreSQL").await;
    let failed = common::next_event(
        &thread.window.app,
        AgentEvent::Error { message: "gone".into() },
    );
    thread.window.send(failed).await;
    assert!(thread.sees(EXPIRED) && thread.sees(DATABASE));
    for text in ["Skip", "Send answer"] {
        assert!(!thread.sees(text), "{text}");
    }
    thread.window.press("Other").await;
    assert!(!thread.sees("Type your answer"));
    assert!(thread.window.app.questions(&id).is_empty());
}

#[tokio::test]
async fn ca7_a_request_withdrawn_just_before_my_click_is_not_approved() {
    let mut thread = asked("retira").await;
    std::fs::write(fake().join("withdraw"), "").unwrap();
    // The agent says it, and the window has not read it yet.
    let withdrawn = pull_until(&mut thread.run, |text| text.contains("AttentionResolved")).await;
    assert!(thread.sees("Approve"));
    thread.window.press("Approve").await;
    let error = "The answer did not reach the agent: Claude is not waiting any more";
    assert_eq!(thread.error(), Some(error));
    assert!(thread.sees(error));
    for message in withdrawn {
        thread.window.send(message).await;
    }
    std::fs::write(fake().join("go"), "").unwrap();
    thread.end().await;
    assert_eq!(thread.window.app.activity(), ["Ran touch a.txt · failed"]);
}

/// The next request takes the place of one that went away: a click meant for that one approves
/// nothing unread.
#[tokio::test]
async fn ca7_a_click_does_not_approve_what_just_took_its_place() {
    let mut thread = asked("permiso").await;
    let id = thread.ids[0].clone();
    let next = AgentEvent::Approval {
        id: "next".into(),
        title: "Run this command?".into(),
        detail: "rm -r build".into(),
        subagent: None,
    };
    let next = common::next_event(&thread.window.app, next);
    thread.window.send(next).await;
    let first = thread.window.app.approvals(&id)[0].id.clone();
    let gone = AgentEvent::AttentionResolved { id: first };
    let gone = common::next_event(&thread.window.app, gone);
    thread.window.send(gone).await;

    thread.window.press("Approve").await;
    assert_eq!(thread.window.app.approvals(&id).len(), 1);
    tokio::time::sleep(ANSWER_PAUSE).await;
    thread.window.press("Approve").await;
    assert!(thread.window.app.approvals(&id).is_empty());
    thread.window.send(Message::Stop).await;
    thread.end().await;
}

/// In a small window, and with a question that does not fit.
#[tokio::test]
async fn ca1_the_answers_and_the_field_of_other_are_in_sight() {
    let mut thread = asked("permiso").await;
    let id = thread.ids[0].clone();
    let first = thread.window.app.approvals(&id)[0].id.clone();
    let gone = AgentEvent::AttentionResolved { id: first };
    let gone = common::next_event(&thread.window.app, gone);
    thread.window.send(gone).await;
    let question = |text: &str| Question {
        text: text.into(),
        options: ["One", "Two", "Three", "Four"]
            .map(|label| QuestionOption {
                label: label.into(),
                description: "What it does and why, as Claude writes it. ".repeat(5),
            })
            .into(),
        multiple: false,
    };
    let ask = AgentEvent::Question {
        id: "long".into(),
        questions: vec![question("Which one?")],
        subagent: None,
    };
    let ask = common::next_event(&thread.window.app, ask);
    thread.window.send(ask).await;

    for size in [SIZE, Size::new(800.0, 520.0), Size::new(700.0, 480.0)] {
        thread.window.resize(size).await;
        let button = thread.window.visible("Send answer").expect("it is in sight");
        assert!(button.y + button.height < size.height && button.height > 12.0);
        let card = thread.window.visible(iced::widget::Id::new("request")).unwrap();
        for _ in 0..4 {
            thread.window.wheel_at(card.center(), 600.0).await;
        }
        thread.window.press("One").await;
        for _ in 0..4 {
            thread.window.wheel_at(card.center(), -600.0).await;
        }
        thread.window.press("Other").await;
        let field = thread.window.visible(iced::widget::Id::new("other-0"));
        assert!(field.is_some_and(|field| field.height > 28.0), "{size:?}: {field:?}");
    }
    thread.window.send(Message::Stop).await;
    thread.end().await;
}

#[tokio::test]
async fn ca7_a_double_click_does_not_answer_the_next_question() {
    let mut thread = asked("pregunta").await;
    let id = thread.ids[0].clone();
    let next = AgentEvent::Question {
        id: "next".into(),
        questions: vec![Question {
            text: "And now?".into(),
            options: vec![QuestionOption {
                label: "Go on".into(),
                description: String::new(),
            }],
            multiple: false,
        }],
        subagent: None,
    };
    let next = common::next_event(&thread.window.app, next);
    thread.window.send(next).await;
    assert!(thread.sees("1 of 2"));

    thread.window.press("Skip").await;
    assert!(thread.sees("And now?") && !thread.sees("1 of 2"));
    thread.window.press("Skip").await;
    thread.window.press("Go on").await;
    assert_eq!(thread.window.app.questions(&id).len(), 1);
    // The second click did not choose either.
    tokio::time::sleep(ANSWER_PAUSE).await;
    thread.window.press("Send answer").await;
    assert_eq!(thread.window.app.questions(&id).len(), 1);
    thread.window.press("Go on").await;
    thread.window.press("Send answer").await;
    assert!(thread.window.app.questions(&id).is_empty());
    // An answer goes only to its thread.
    let wrong = Message::Respond {
        conversation_id: thread.ids[1].clone(),
        request_id: "next".into(),
        allow: true,
    };
    assert!(iced_runtime::task::into_stream(thread.window.app.update(wrong)).is_none());
}

#[tokio::test]
async fn ca8_what_i_decline_is_not_a_failure() {
    let mut thread = asked("permiso").await;
    thread.window.press("Decline").await;
    thread.end().await;
    let row = "Declined · touch a.txt && echo ok";
    assert_eq!(thread.window.app.activity(), [row]);
    let took = ["Worked for 0s", "Worked for 1s", "Worked for 2s"];
    let took = took.into_iter().find(|took| thread.sees(took)).expect("without `1 failed`");
    thread.window.press(took).await;
    assert!(thread.sees(row));
}

/// #35: what is read stays where it is.
#[tokio::test]
async fn a_question_does_not_move_what_is_being_read() {
    let (_dir, mut app, ids) = chats(&["A"]).await;
    open(&mut app, &ids[0]).await;
    let long = "line\n".repeat(80);
    let sending = start(&mut app, &format!("hola\n{long}"));
    finish(&mut app, sending).await;
    let mut run = start(&mut app, "pregunta");
    let mut window = Window::open(app, SIZE).await;
    let mut question = None;
    while question.is_none() {
        match run.next().await.expect("it asks") {
            message @ Message::Agent(AgentNotification {
                event: AgentEvent::Question { .. },
                ..
            }) => question = Some(message),
            message => window.send(message).await,
        }
    }
    window.wheel(400.0).await;
    let (offset, height, _) = window.scrolled();
    assert!(!window.at_end());

    window.send(question.unwrap()).await;

    let (after, smaller, _) = window.scrolled();
    assert!(smaller < height, "the card is there");
    assert_eq!(after, offset);
    window.press("Other").await;
    assert_eq!(window.scrolled().0, offset);
    window.send(Message::Stop).await;
    window.finish(run).await;
}
