//! S10: the conversation beside a thread, in a window without a screen, against talo-core's fake
//! `claude`, first on `PATH`.

mod common;

use std::path::Path;
use std::time::Duration;

use common::claude::{chats, fake, open, outputs, pull_until, start};
use common::window::Window;
use iced::futures::stream::BoxStream;
use iced::keyboard::{self, Key, Location, Modifiers, key};
use iced::widget::text_editor;
use iced::Size;
use iced_test::selector::id;
use talo_app::side_panel::side_chat::{self, Action, EMPTY, GIVE};
use talo_app::side_panel::{self, Kind, TabId};
use talo_app::{ANSWER_PAUSE, App, Message, close_dialog, delete_dialog, details};
use talo_core::models::MessageStatus;
use tempfile::TempDir;

const SIZE: Size = Size::new(1280.0, 800.0);

struct Setup {
    dir: TempDir,
    window: Window,
    ids: Vec<String>,
}

/// A and B, with A open and answered once, and the panel on its side tab.
async fn beside() -> Setup {
    let (dir, app, ids) = chats(&["A", "B"]).await;
    beside_first(dir, app, ids).await
}

async fn beside_first(dir: TempDir, mut app: App, ids: Vec<String>) -> Setup {
    open(&mut app, &ids[0]).await;
    let run = start(&mut app, "hola");
    let mut window = Window::open(app, SIZE).await;
    window.finish(run).await;
    until_stored(&mut window).await;
    window.send(Message::SidePanel(side_panel::Event::Open(Kind::SideChat))).await;
    rest(&mut window).await;
    Setup { dir, window, ids }
}

/// The reply is loaded once more when it ends; from then on it can be opened.
async fn until_stored(window: &mut Window) {
    for _ in 0..50 {
        if window.app.can_open(Kind::SideChat) {
            return;
        }
        window.wait(Duration::from_millis(50)).await;
    }
    panic!("it cannot be opened");
}

async fn rest(window: &mut Window) {
    for _ in 0..150 {
        if !window.moves() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(16)).await;
    }
    panic!("it never rests");
}

fn press(named: key::Named) -> keyboard::Event {
    keyboard::Event::KeyPressed {
        key: Key::Named(named),
        modified_key: Key::Named(named),
        physical_key: key::Physical::Unidentified(key::NativeCode::Unidentified),
        location: Location::Standard,
        modifiers: Modifiers::empty(),
        text: None,
        repeat: false,
    }
}

/// Everything of the thread that must stay: its messages, its place in the sidebar and its badges.
fn thread_of(app: &App) -> String {
    let messages = &app.chat().unwrap().messages;
    let messages: Vec<_> = messages.iter().map(|m| (&m.id, &m.content, m.status)).collect();
    let of = |row: &talo_app::sidebar::ThreadRow| (row.label.clone(), row.detail.clone());
    let row = |chat: &talo_core::models::Conversation| (chat.id.clone(), chat.updated_at.clone());
    let rows: Vec<_> = app.sidebar().recent_chats().into_iter().map(row).collect();
    let threads = app.threads();
    let seen: Vec<_> = threads.active.iter().chain(&threads.working).map(of).collect();
    format!("{messages:?} {rows:?} {seen:?}")
}

impl Setup {
    fn tab(&self) -> TabId {
        self.window.app.side_tab().expect("a tab is shown").0
    }

    fn say(&self, action: Action) -> Message {
        Message::SideChat(side_chat::Event { tab: self.tab(), action })
    }

    async fn write(&mut self, text: &str) {
        let edit = text_editor::Edit::Paste(std::sync::Arc::new(text.to_owned()));
        let edit = self.say(Action::Edit(text_editor::Action::Edit(edit)));
        self.window.send(edit).await;
    }

    /// Sends `text` beside the thread; the run is left to drive.
    async fn start(&mut self, text: &str) -> BoxStream<'static, Message> {
        self.write(text).await;
        let mut sending = outputs(self.window.app.update(self.say(Action::Send)));
        if self.window.app.side_chat().is_some() {
            return sending;
        }
        // The first one creates it.
        let created = self.window.next(&mut sending).await.expect("it is created");
        outputs(self.window.app.update(created))
    }

    async fn ask(&mut self, text: &str) {
        let run = self.start(text).await;
        self.window.finish(run).await;
    }

    async fn until(&mut self, run: &mut BoxStream<'static, Message>, last: &str) {
        for message in pull_until(run, |text| text.contains(last)).await {
            self.window.send(message).await;
        }
    }

    fn side_id(&self) -> String {
        self.window.app.side_chat().expect("it began").conversation.id.clone()
    }

    fn said(&self) -> Vec<(String, MessageStatus)> {
        let messages = &self.window.app.side_chat().expect("it began").messages;
        messages.iter().map(|m| (m.content.clone(), m.status)).collect()
    }

    fn count(&self, query: &str) -> i64 {
        count(self.dir.path(), query)
    }

    /// Runs what is left until `query` counts `wanted`.
    async fn until_count(&mut self, query: &str, wanted: i64) {
        for _ in 0..50 {
            if self.count(query) == wanted {
                return;
            }
            self.window.wait(Duration::from_millis(50)).await;
        }
        panic!("{query}: {}, not {wanted}", self.count(query));
    }
}

const SIDES: &str = "SELECT count(*) FROM conversations WHERE side_of IS NOT NULL";

fn count(dir: &Path, query: &str) -> i64 {
    let data = rusqlite::Connection::open(dir.join("talo.db")).unwrap();
    data.query_row(query, [], |row| row.get(0)).unwrap()
}

#[tokio::test]
async fn s10_it_opens_only_beside_a_thread_its_agent_has_begun() {
    let (_dir, mut app, ids) = chats(&["A", "B"]).await;
    open(&mut app, &ids[0]).await;
    assert!(!app.can_open(Kind::SideChat), "there is nothing to start from");
    let run = start(&mut app, "hola");
    let mut window = Window::open(app, SIZE).await;
    window.finish(run).await;
    until_stored(&mut window).await;
    window.send(Message::Open(ids[1].clone())).await;
    assert!(!window.app.can_open(Kind::SideChat));
    window.send(Message::NewConversation).await;
    assert!(!window.app.can_open(Kind::SideChat));
}

#[tokio::test]
async fn s10_opened_it_is_empty_has_the_keyboard_and_does_not_repeat() {
    let mut beside = beside().await;
    let place = beside.window.visible(EMPTY).expect("one line says what it is");
    let panel = beside.window.visible(id("side-panel")).unwrap();
    assert!((place.center_x() - panel.center_x()).abs() < 2.0);
    let field = beside.window.visible(id("side-composer")).unwrap();
    assert!(panel.y + panel.height - (field.y + field.height) <= 16.5, "at the bottom");
    assert_eq!(beside.count(SIDES), 0, "nothing is stored until something is asked");

    beside.window.write("why?").await;
    assert_eq!(beside.window.app.side_chat_text().unwrap().trim_end(), "why?");
    assert_eq!(beside.window.app.composer_text().trim_end(), "");
    let tab = beside.tab();
    beside.window.send(Message::SidePanel(side_panel::Event::Open(Kind::SideChat))).await;
    assert_eq!((beside.tab(), beside.window.app.side_tabs().len()), (tab, 1));
}

#[tokio::test]
async fn s10_a_question_is_answered_there_and_the_thread_stays_as_it_was() {
    let mut beside = beside().await;
    let before = thread_of(&beside.window.app);
    beside.window.write("hola?").await;
    beside.window.key(press(key::Named::Enter)).await;
    for _ in 0..50 {
        if beside.window.app.side_chat().is_some() && !beside.window.app.is_busy() {
            break;
        }
        beside.window.wait(Duration::from_millis(50)).await;
    }
    let said = [
        ("hola?".to_owned(), MessageStatus::Completed),
        ("Hola mundo".to_owned(), MessageStatus::Completed),
    ];
    assert_eq!(beside.said(), said);
    assert_eq!(beside.window.app.side_chat_text().unwrap().trim_end(), "");
    assert!(beside.window.visible(EMPTY).is_none());
    assert!(beside.window.visible(id("side-messages")).is_some());
    assert_eq!(thread_of(&beside.window.app), before);

    // Its session is a copy of the thread's; the next message goes on in it.
    beside.ask("otra").await;
    assert_eq!(beside.said().len(), 4);
    let (thread, side) = (beside.ids[0].clone(), beside.side_id());
    let query = format!("SELECT count(*) FROM conversations WHERE id = '{side}' AND side_of = '{thread}'");
    assert_eq!(beside.count(&query), 1);
    let session = |id: &str| -> String {
        let data = rusqlite::Connection::open(beside.dir.path().join("talo.db")).unwrap();
        let query = "SELECT external_id FROM external_sessions WHERE conversation_id = ?";
        data.query_row(query, [id], |row| row.get(0)).unwrap()
    };
    let (thread, side) = (session(&thread), session(&side));
    assert_ne!(thread, side);
    let log = std::fs::read_to_string(fake().join("log")).unwrap();
    let forks = log.lines().filter(|line| line.contains("--fork-session") && line.contains(&thread));
    assert_eq!(forks.count(), 1);
    let goes_on = |line: &&str| line.contains(&format!("--resume {side}"));
    assert_eq!(log.lines().filter(goes_on).count(), 1);
}

#[tokio::test]
async fn s10_no_list_has_it_and_the_thread_shows_no_badge() {
    let mut beside = beside().await;
    let mut run = beside.start("lento").await;
    beside.until(&mut run, "Delta").await;
    let app = &beside.window.app;
    assert_eq!(app.sidebar().recent_chats().len(), 2);
    let threads = app.threads();
    assert!(threads.working.is_empty(), "the thread itself does not work");
    assert!(!app.is_running() && app.can_send());
    assert!(app.is_busy(), "but something does");
    beside.window.send(beside.say(Action::Stop)).await;
    beside.window.finish(run).await;
    let threads = beside.window.app.threads();
    assert!(threads.working.is_empty() && threads.active.iter().all(|row| row.detail.is_none()));
}

#[tokio::test]
async fn s10_both_work_at_once() {
    let mut beside = beside().await;
    let mut main = start(&mut beside.window.app, "lento");
    beside.until(&mut main, "Delta").await;
    beside.ask("hola").await;
    assert_eq!(beside.said()[1].0, "Hola mundo");
    let app = &beside.window.app;
    assert!(app.is_running(), "the thread goes on");
    assert_eq!(app.chat().unwrap().messages.last().unwrap().content, "Pensando");
    beside.window.send(Message::Stop).await;
    beside.window.finish(main).await;
}

#[tokio::test]
async fn s10_stop_and_esc_stop_only_what_is_beside() {
    let mut beside = beside().await;
    for stop in ["button", "esc"] {
        let mut run = beside.start("lento").await;
        beside.until(&mut run, "Delta").await;
        if stop == "button" {
            beside.window.press(id("side-composer-action")).await;
        } else {
            // With something written, Esc is not for the reply.
            beside.window.press(id("side-composer-field")).await;
            beside.window.write("x").await;
            beside.window.key(press(key::Named::Escape)).await;
            assert!(beside.window.app.is_busy());
            beside.write("").await;
            beside.window.send(beside.say(Action::Edit(text_editor::Action::SelectAll))).await;
            let delete = text_editor::Action::Edit(text_editor::Edit::Delete);
            beside.window.send(beside.say(Action::Edit(delete))).await;
            beside.window.press(id("side-composer-field")).await;
            beside.window.key(press(key::Named::Escape)).await;
        }
        beside.window.finish(run).await;
        let last = beside.said().pop().unwrap();
        assert_eq!(last, ("Pensando".to_owned(), MessageStatus::Interrupted), "{stop}");
        assert!(!beside.window.app.is_busy());
    }
}

#[tokio::test]
async fn s10_esc_without_a_field_is_for_the_one_used_last() {
    let mut beside = beside().await;
    let mut main = start(&mut beside.window.app, "lento");
    beside.until(&mut main, "Delta").await;
    let mut run = beside.start("lento").await;
    beside.until(&mut run, "Delta").await;
    let side = beside.side_id();
    // A press out of its field takes the keyboard from it.
    let messages = beside.window.visible(id("side-panel")).unwrap();
    let at = iced::Point::new(messages.center_x(), messages.y + 300.0);
    beside.window.click(at).await;
    beside.window.send(Message::Escape).await;
    beside.window.finish(run).await;
    assert_eq!(beside.said().pop().unwrap().1, MessageStatus::Interrupted);
    assert!(beside.window.app.is_running(), "the thread goes on");
    assert_eq!(beside.side_id(), side);
    beside.window.send(Message::Edit(text_editor::Action::SelectAll)).await;
    beside.window.send(Message::Escape).await;
    beside.window.finish(main).await;
    assert!(!beside.window.app.is_running(), "the thread was used last");
}

#[tokio::test(flavor = "multi_thread")]
async fn s10_the_folder_knows_what_works_beside_the_thread() {
    fake();
    let (dir, repo) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let git = |args: &[&str]| {
        let done = std::process::Command::new("git").args(args).current_dir(repo.path()).status();
        assert!(done.unwrap().success(), "git {args:?}");
    };
    git(&["init", "-q", "-b", "main"]);
    git(&[
        "-c", "user.name=Talo", "-c", "user.email=talo@example.com", "-c", "commit.gpgsign=false",
        "commit", "-q", "--allow-empty", "-m", "first",
    ]);
    git(&["branch", "other"]);
    let core = talo_core::Core::initialize(dir.path().to_path_buf()).unwrap();
    let folder = repo.path().to_str().unwrap().to_owned();
    let thread = core.create_conversation(None, "A".into(), Some(folder)).await.unwrap().id;
    drop(core);
    let app = common::boot(dir.path().to_path_buf()).await;
    let mut beside = beside_first(dir, app, vec![thread]).await;
    assert_eq!(beside.window.app.branch_block(), None);
    beside.window.send(Message::Details(details::Event::Toggle)).await;

    // Created, and then at work.
    beside.write("lento").await;
    let mut sending = outputs(beside.window.app.update(beside.say(Action::Send)));
    assert!(beside.window.app.branch_block().is_some());
    let created = beside.window.next(&mut sending).await.expect("it is created");
    let mut run = outputs(beside.window.app.update(created));
    beside.until(&mut run, "Delta").await;
    assert!(beside.window.app.branch_block().is_some());
    git(&["switch", "-q", "-c", "made-beside"]);
    beside.window.send(beside.say(Action::Stop)).await;
    beside.window.finish(run).await;
    assert_eq!(beside.window.app.branch_block(), None);
    for _ in 0..100 {
        if beside.window.count("made-beside") > 0 {
            break;
        }
        beside.window.wait(Duration::from_millis(20)).await;
    }
    assert!(beside.window.count("made-beside") > 0, "it is read again");

    // And no agent begins while the branch changes.
    assert!(beside.window.app.can_send());
    let pick = details::Event::Pick(details::Pick::Branch("other".into()));
    let switch = outputs(beside.window.app.update(Message::Details(pick)));
    assert!(!beside.window.app.can_send());
    beside.window.finish(switch).await;
    assert!(beside.window.app.can_send());
}

#[tokio::test]
async fn s10_it_asks_before_a_change_and_the_request_is_beside_the_thread() {
    let mut beside = beside().await;
    let before = thread_of(&beside.window.app);
    let mut run = beside.start("permiso").await;
    beside.until(&mut run, "Approval").await;
    let panel = beside.window.visible(id("side-panel")).unwrap();
    let approve = beside.window.visible("Approve").expect("it is shown");
    assert!(approve.x > panel.x);
    assert_eq!(thread_of(&beside.window.app), before, "the sidebar does not say it");
    beside.window.click(approve.center()).await;
    beside.window.finish(run).await;
    assert!(beside.said()[1].0.ends_with("permitido"));

    // A question too, with its options.
    tokio::time::sleep(ANSWER_PAUSE).await;
    let mut run = beside.start("pregunta").await;
    beside.until(&mut run, "Question").await;
    beside.window.press("SQLite").await;
    beside.window.press("Send answer").await;
    beside.window.finish(run).await;
    assert_eq!(beside.said().pop().unwrap().0, "respondida");
}

#[tokio::test]
async fn s10_send_to_the_thread_puts_the_reply_in_its_field_without_sending() {
    let mut beside = beside().await;
    assert_eq!(beside.window.count(GIVE), 0, "not in the thread");
    beside.ask("hola").await;
    rest(&mut beside.window).await;
    beside.window.press(GIVE).await;
    assert_eq!(beside.window.app.composer_text().trim_end(), "Hola mundo");
    assert_eq!(beside.window.app.chat().unwrap().messages.len(), 2, "nothing is sent");
    // The field has the keyboard, at the end; what was written stays.
    beside.window.write("!").await;
    beside.window.press(GIVE).await;
    assert_eq!(beside.window.app.composer_text().trim_end(), "Hola mundo!\n\nHola mundo");

    // Under a panel that covers it, the field would not be seen.
    beside.window.send(Message::SidePanel(side_panel::Event::Maximize)).await;
    rest(&mut beside.window).await;
    beside.window.press(GIVE).await;
    rest(&mut beside.window).await;
    assert!(beside.window.app.side_panel_open());
    assert!(beside.window.visible(id("composer")).unwrap().width > 200.0);
}

#[tokio::test]
async fn s10_it_goes_on_while_another_thread_is_open() {
    let mut beside = beside().await;
    let mut run = beside.start("permiso").await;
    beside.until(&mut run, "Approval").await;
    let id = beside.side_id();
    beside.window.send(Message::Open(beside.ids[1].clone())).await;
    assert!(beside.window.app.side_chat().is_none());
    assert!(beside.window.visible("Approve").is_none());
    let request = beside.window.app.approvals(&id)[0].id.clone();
    let answer = Message::Respond { conversation_id: id, request_id: request, allow: true };
    beside.window.send(answer).await;
    beside.window.finish(run).await;
    beside.window.send(Message::Open(beside.ids[0].clone())).await;
    assert!(beside.said()[1].0.ends_with("permitido"));
    assert!(beside.window.visible("permitido").is_some() || beside.window.count("permiso") > 0);
}

#[tokio::test]
async fn s10_closing_its_tab_stops_it_and_ends_it() {
    let mut beside = beside().await;
    let before = thread_of(&beside.window.app);
    let mut run = beside.start("lento").await;
    beside.until(&mut run, "Delta").await;
    assert_eq!(beside.count(SIDES), 1);
    let tab = beside.tab();
    beside.window.send(Message::SidePanel(side_panel::Event::Close(tab))).await;
    beside.window.finish(run).await;
    beside.until_count(SIDES, 0).await;
    assert!(!beside.window.app.is_busy());
    assert_eq!(thread_of(&beside.window.app), before, "what it says late is of no thread");
    assert!(beside.window.app.error().is_none());
    beside.window.send(Message::SidePanel(side_panel::Event::Open(Kind::SideChat))).await;
    assert!(beside.window.app.side_chat().is_none(), "another one begins");
}

#[tokio::test]
async fn s10_created_after_its_tab_was_closed_it_is_ended_too() {
    let mut beside = beside().await;
    beside.write("hola").await;
    let mut sending = outputs(beside.window.app.update(beside.say(Action::Send)));
    assert!(beside.window.app.is_busy(), "it counts from the start");
    let created = beside.window.next(&mut sending).await.unwrap();
    let tab = beside.tab();
    beside.window.send(Message::SidePanel(side_panel::Event::Close(tab))).await;
    beside.window.send(created).await;
    beside.until_count(SIDES, 0).await;
    assert!(!beside.window.app.is_busy() && beside.window.app.side_chat().is_none());
}

#[tokio::test]
async fn s10_an_error_says_why_and_gives_the_text_back() {
    let mut beside = beside().await;
    beside.write("hola").await;
    drop(outputs(beside.window.app.update(beside.say(Action::Send))));
    beside.window.send(beside.say(Action::Created(Err("no room".into())))).await;
    assert!(beside.window.visible("Could not start it: no room").is_some());
    assert_eq!(beside.window.app.side_chat_text().unwrap().trim_end(), "hola");

    beside.window.send(beside.say(Action::Edit(text_editor::Action::SelectAll))).await;
    let run = beside.start("muere").await;
    assert_eq!(beside.window.count("Could not start it: no room"), 0);
    beside.window.finish(run).await;
    let error = beside.window.app.side_chat().unwrap().error.clone().expect("it says so");
    assert!(error.contains("se rompió algo"), "{error}");
    assert!(beside.window.visible(error.as_str()).is_some());
    assert_eq!(beside.window.app.side_chat_text().unwrap().trim_end(), "muere");
    assert_eq!(beside.window.app.chat().unwrap().error, None);
    assert_eq!(beside.window.app.composer_text().trim_end(), "");
}

#[tokio::test]
async fn s10_closing_the_window_counts_it_and_stops_it() {
    let mut beside = beside().await;
    let mut run = beside.start("lento").await;
    beside.until(&mut run, "Delta").await;
    let id = iced::window::Id::unique();
    beside.window.send(Message::CloseRequested(id)).await;
    assert!(beside.window.visible(close_dialog::title(1).as_str()).is_some());
    assert!(!beside.window.app.exiting());
    beside.window.send(Message::StopAndClose).await;
    beside.window.finish(run).await;
    for _ in 0..50 {
        if beside.window.app.exiting() {
            break;
        }
        beside.window.wait(Duration::from_millis(50)).await;
    }
    assert!(beside.window.app.exiting());
}

#[tokio::test]
async fn s10_it_goes_with_its_thread() {
    let mut beside = beside().await;
    beside.ask("hola").await;
    beside.window.send(Message::Delete(delete_dialog::Event::Ask)).await;
    beside.window.send(Message::Delete(delete_dialog::Event::Confirm)).await;
    beside.until_count("SELECT count(*) FROM conversations", 1).await;
    assert_eq!(beside.count("SELECT count(*) FROM messages"), 0);
    assert!(beside.window.app.side_chat().is_none());
    assert!(beside.window.app.sidebar_error().is_none());
}

#[tokio::test]
async fn s10_the_next_start_has_none_left() {
    let mut beside = beside().await;
    beside.ask("hola").await;
    assert_eq!(beside.count(SIDES), 1);
    let Setup { dir, window, .. } = beside;
    drop(window);
    let app = common::boot(dir.path().to_path_buf()).await;
    assert_eq!(count(dir.path(), SIDES), 0);
    assert_eq!(app.sidebar().recent_chats().len(), 2);
}

#[tokio::test]
async fn s10_nothing_moves_at_rest() {
    let mut beside = beside().await;
    assert!(!beside.window.moves());
    beside.ask("hola").await;
    rest(&mut beside.window).await;
    for _ in 0..5 {
        tokio::time::sleep(Duration::from_millis(20)).await;
        assert!(!beside.window.moves());
    }
    assert!(!beside.window.app.ticks() && !beside.window.app.markdown_pending());
}

/// The end of a long reply is seen as it arrives, and the thread's place does not move.
#[tokio::test]
async fn s10_it_has_its_own_scroll() {
    let mut beside = beside().await;
    for _ in 0..6 {
        beside.ask("hola\n\nhola\n\nhola").await;
    }
    rest(&mut beside.window).await;
    let field = beside.window.visible(id("side-composer")).unwrap();
    let last = beside.window.visible(id("give"));
    assert!(last.is_none_or(|last| last.y < field.y));
    let (offset, ..) = beside.window.scrolled();
    let panel = beside.window.visible(id("side-panel")).unwrap();
    let messages = beside.window.visible(id("side-messages")).unwrap();
    assert!(messages.x >= panel.x && messages.y + messages.height <= field.y);
    beside.window.wheel_at(messages.center(), 200.0).await;
    assert_eq!(beside.window.scrolled().0, offset);
    assert!(beside.window.app.can_send());
}
