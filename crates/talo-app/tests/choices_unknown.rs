//! HU #33 CA7: Claude Code does not give its models. Alone, since its fake `claude` is one per
//! binary.

mod common;

use common::claude::{chats, fake, start};
use common::window::Window;
use iced::Size;
use talo_app::Message;
use talo_app::choices::{Control, Event, NOT_LOADED, RETRY};

#[tokio::test]
async fn ca7_the_menu_says_so_messages_go_on_and_retry_loads_them() {
    let missing = fake().join("no-models");
    std::fs::write(&missing, "").unwrap();
    let (_dir, app, ids) = chats(&["A"]).await;
    let mut window = Window::open(app, Size::new(1100.0, 700.0)).await;
    let wait = std::time::Duration::from_secs(2);
    window.send(Message::Open(ids[0].clone())).await;
    window.send(Message::Choices(Event::Toggle(Control::Model))).await;
    window.wait(wait).await;
    assert_eq!(NOT_LOADED, "Could not load models");
    assert!(window.visible(NOT_LOADED.to_owned()).is_some());
    assert_eq!(window.app.menu_options(), ["Claude default"]);

    window.press("Claude default".to_owned()).await;
    let run = start(&mut window.app, "hola");
    window.finish(run).await;
    let chat = window.app.chat().unwrap();
    assert_eq!((chat.messages.len(), &chat.error), (2, &None));
    assert_eq!(chat.messages[1].content, "Hola mundo");

    std::fs::remove_file(missing).unwrap();
    window.send(Message::Choices(Event::Toggle(Control::Model))).await;
    window.press(RETRY.to_owned()).await;
    window.wait(wait).await;
    assert_eq!(window.app.menu_options().len(), 4);
    assert_eq!(window.count(NOT_LOADED), 0);
}
