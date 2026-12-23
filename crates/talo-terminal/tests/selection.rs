//! HU #45: selecting with the mouse (CA1), copying (CA2) and their borders (CA7).

mod common;

use std::time::{Duration, Instant};

use common::{Request, press, press_char, sh, start};
use iced::keyboard::key::{Code, Named};
use iced::keyboard::{Key, Modifiers};
use iced::mouse::Button;
use talo_terminal::config::{Config, Setting};
use talo_terminal::term::{DEFAULT_BG, DEFAULT_FG};

fn set<T>(value: T) -> Setting<T> {
    Setting {
        value,
        source: None,
    }
}

#[test]
fn ca1_dragging_highlights_what_it_covers_with_the_configured_colors() {
    let config = Config {
        selection_background: set(Some([1, 2, 3])),
        selection_foreground: set(Some([4, 5, 6])),
        ..Config::default()
    };
    // Retina scale: positions are points, cells physical pixels.
    let mut t = start(
        "printf 'hello world\\nsecond line'; read x",
        80,
        24,
        2.0,
        config,
    );
    t.wait_for("second line");
    t.drag(t.at(6.1, 0.5), t.at(5.9, 1.5));
    let rows = &t.session.grid().rows;
    assert_eq!(rows[0].selection, Some((6, 79)));
    assert_eq!(rows[1].selection, Some((0, 5)));
    assert_eq!(rows[2].selection, None);
    for cell in &rows[0].cells[6..] {
        assert_eq!((cell.fg, cell.bg), ([4, 5, 6], Some([1, 2, 3])));
    }
    let before = &rows[0].cells[5];
    assert_eq!((before.fg, before.bg), (DEFAULT_FG, None));
    assert_eq!(t.copy(), [Request::Write("world\nsecond".into())]);
}

#[test]
fn ca1_without_configured_colors_the_text_and_background_swap() {
    let mut t = sh("printf 'ab\\033[31;44mcd\\033[0m'; read x");
    t.wait_for("abcd");
    let (red, blue) = {
        let cell = &t.session.grid().rows[0].cells[2];
        (cell.fg, cell.bg.expect("a blue background"))
    };
    t.drag(t.at(0.1, 0.5), t.at(3.9, 0.5));
    let cells = &t.session.grid().rows[0].cells;
    assert_eq!((cells[0].fg, cells[0].bg), (DEFAULT_BG, Some(DEFAULT_FG)));
    assert_eq!((cells[2].fg, cells[2].bg), (blue, Some(red)));
    assert_eq!((cells[4].fg, cells[4].bg), (DEFAULT_FG, None));
}

#[test]
fn ca1_double_click_takes_the_word_triple_the_line_and_a_click_nothing() {
    let mut t = sh("printf 'one two three\\nother'; read x");
    t.wait_for("other");
    let word = t.at(5.5, 0.5);
    t.click(word);
    assert_eq!(t.highlighted(), [] as [&str; 0]);
    t.click(word);
    assert_eq!(t.highlighted(), ["two"]);
    t.click(word);
    assert_eq!(t.highlighted(), ["one two three"]);
    t.click(t.at(1.5, 1.5));
    assert_eq!(t.highlighted(), [] as [&str; 0]);
    let first = &t.session.grid().rows[0].cells[0];
    assert_eq!(
        (first.fg, first.bg),
        (DEFAULT_FG, None),
        "the highlight is gone"
    );
}

#[test]
fn ca1_a_wide_char_is_highlighted_whole() {
    let mut t = sh("printf 'a漢b'; read x");
    t.wait_for("漢");
    t.drag(t.at(0.1, 0.5), t.at(1.9, 0.5));
    let cells = &t.session.grid().rows[0].cells;
    assert_eq!(
        cells[1].bg.is_some(),
        cells[2].bg.is_some(),
        "both halves alike"
    );
    // Backwards from `b`: the wide char's second half brings the first one.
    t.drag(t.at(3.9, 0.5), t.at(2.1, 0.5));
    let cells = &t.session.grid().rows[0].cells;
    assert!(cells[1].bg.is_some() && cells[2].bg.is_some() && cells[3].bg.is_some());
    assert_eq!(t.copy(), [Request::Write("漢b".into())]);
}

#[test]
fn ca1_dragging_past_the_edges_scrolls_and_goes_on_selecting() {
    let mut t = sh("seq 1 100; printf end; read x");
    t.wait_for("end");
    assert_eq!(t.session.grid().row_text(0), "78");
    // From `end` (the last row) to above the widget.
    t.press(Button::Left, t.at(2.9, 23.5));
    t.move_to(t.at(0.1, -2.0));
    let mut now = Instant::now();
    for _ in 0..10 {
        now += Duration::from_secs(1);
        t.redraw(now);
    }
    assert_eq!(t.session.grid().row_text(0), "68", "one row per tick");
    // Not more often than the ticks.
    t.redraw(now);
    assert_eq!(t.session.grid().row_text(0), "68");
    t.release(Button::Left, t.at(0.1, -2.0));
    t.redraw(now + Duration::from_secs(1));
    assert_eq!(
        t.session.grid().row_text(0),
        "68",
        "released: no more scrolling"
    );
    let mut expected: Vec<String> = (68..=100).map(|n| n.to_string()).collect();
    expected.push("end".into());
    assert_eq!(t.copy(), [Request::Write(expected.join("\n"))]);

    // And down again, from the first row shown to below the widget.
    t.press(Button::Left, t.at(0.1, 0.5));
    t.move_to(t.at(2.9, 30.0));
    for _ in 0..3 {
        now += Duration::from_secs(1);
        t.redraw(now);
    }
    assert_eq!(t.session.grid().row_text(0), "71");
    let Some(Request::Write(text)) = t.copy().pop() else {
        panic!("nothing copied");
    };
    assert!(
        text.starts_with("68\n69\n") && text.ends_with("\n94"),
        "{text:?}"
    );
}

#[test]
fn ca2_a_line_of_120_chars_wrapped_at_80_columns_is_copied_as_one() {
    let line: String = ('a'..='z').cycle().take(120).collect();
    let mut t = sh(&format!("printf '{line}'; read x"));
    t.wait_for(&line[80..]);
    t.drag(t.at(0.1, 0.5), t.at(39.9, 1.5));
    assert_eq!(t.copy(), [Request::Write(line)]);
}

#[test]
fn ca2_spaces_at_the_end_of_each_line_are_not_copied() {
    let mut t = sh("printf 'one   \\n  two  \\n     \\nend'; read x");
    t.wait_for("end");
    t.drag(t.at(0.1, 0.5), t.at(2.9, 3.5));
    assert_eq!(t.copy(), [Request::Write("one\n  two\n\nend".into())]);
}

/// Shows the bytes it reads; the tty turns none of them into signals or lines.
const SHOW_KEYS: &str = "stty raw -echo; printf 'ready '; cat -v";

#[test]
fn ca2_without_a_selection_cmd_c_does_nothing() {
    // Kitty keyboard, all keys reported, releases too: the mode where Cmd+C has an encoding.
    let mut t = sh("stty raw -echo; printf '\\033[=31uready '; cat -v");
    t.wait_for("ready");
    assert_eq!(t.copy(), []);
    let released = iced::keyboard::Event::KeyReleased {
        key: Key::Character("c".into()),
        modified_key: Key::Character("c".into()),
        physical_key: iced::keyboard::key::Physical::Code(Code::KeyC),
        location: iced::keyboard::Location::Standard,
        modifiers: Modifiers::empty(),
    };
    assert_eq!(t.key(released), []);
    t.session.input(b"mark");
    t.wait_for("mark");
    assert_eq!(t.screen().trim_end(), "ready mark");
}

#[test]
fn ca2_ctrl_c_still_interrupts_with_a_selection() {
    let mut t = sh("trap 'echo interrupted; exit' INT; echo ready; while :; do sleep 0.05; done");
    t.wait_for("ready");
    t.drag(t.at(0.1, 0.5), t.at(4.9, 0.5));
    assert_eq!(t.highlighted(), ["ready"]);
    assert_eq!(t.key(press_char('c', Code::KeyC, Modifiers::CTRL)), []);
    t.wait_for("interrupted");
}

#[test]
fn ca7_typing_removes_the_selection_but_a_modifier_alone_does_not() {
    let mut t = sh(&format!("printf '\\033[=31u'; {SHOW_KEYS}"));
    t.wait_for("ready");
    t.drag(t.at(0.1, 0.5), t.at(4.9, 0.5));
    // With all keys reported, Cmd itself is sent to the program.
    t.key(press(
        Key::Named(Named::Super),
        Code::SuperLeft,
        Modifiers::LOGO,
        None,
    ));
    assert_eq!(t.highlighted(), ["ready"]);
    t.type_text("x");
    assert_eq!(t.highlighted(), [] as [&str; 0]);
    assert_eq!(t.copy(), []);
}

#[test]
fn ca7_the_text_of_a_shell_that_exited_can_be_copied() {
    // It leaves the mouse and bracketed paste modes on, as a killed program does.
    let mut t = sh("printf '\\033[?1000h\\033[?2004hlast words'");
    t.wait_closed();
    t.drag(t.at(0.1, 0.5), t.at(3.9, 0.5));
    assert_eq!(t.highlighted(), ["last"]);
    assert_eq!(t.copy(), [Request::Write("last".into())]);
}
