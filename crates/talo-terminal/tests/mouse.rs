//! HU #45: the wheel (CA5) and the mouse (CA6) inside programs. The programs show what they
//! receive with `cat -v`.

mod common;

use common::{Request, Terminal, sh, start};
use iced::keyboard::Modifiers;
use iced::mouse::{self, Button, ScrollDelta};
use talo_terminal::config::Config;

/// A program that sets `modes` (as `?1000h`) and shows its input after `ready `.
fn program(modes: &[&str], scale: f32) -> Terminal {
    let modes: String = modes.iter().map(|mode| format!("\\033[{mode}")).collect();
    let script = format!("stty raw -echo; printf '{modes}ready '; cat -v");
    let mut t = start(&script, 80, 24, scale, Config::default());
    t.wait_for("ready");
    t
}

fn assert_received(t: &mut Terminal, expected: &str) {
    t.session.input(b"<end>");
    t.wait_for("<end>");
    let screen = t.screen().replace('\n', "");
    assert_eq!(screen, format!("ready {expected}<end>"));
}

#[test]
fn ca5_a_program_with_the_mouse_gets_the_wheel() {
    let mut t = program(&["?1000h", "?1006h"], 1.0);
    t.wheel(1.0);
    t.wheel(-2.0);
    assert_received(&mut t, "^[[<64;10;5M^[[<65;10;5M^[[<65;10;5M");
}

#[test]
fn ca5_on_the_alternate_screen_the_wheel_is_three_arrows_per_notch() {
    let mut t = program(&["?1049h", "H"], 1.0);
    t.wheel(1.0);
    t.wheel(-1.0);
    assert_received(&mut t, "^[[A^[[A^[[A^[[B^[[B^[[B");
    // Application cursor keys, as `less` sets.
    let mut t = program(&["?1049h", "H", "?1h"], 1.0);
    t.wheel(-1.0);
    assert_received(&mut t, "^[OB^[OB^[OB");
}

/// The issue's example, with the real `less`.
#[test]
fn ca5_the_wheel_moves_less_through_its_text() {
    let mut t = sh("unset LESS LESSOPEN; seq 1 5000 | less");
    t.wait_for("1\n2\n3\n");
    t.wait_for("23\n:");
    t.wheel(-2.0);
    t.wait_for("29\n:");
    assert_eq!(t.session.grid().row_text(0), "7");
    t.wheel(1.0);
    assert!(
        t.pump(|session| session.grid().row_text(0) == "4"),
        "{}",
        t.screen()
    );
}

#[test]
fn ca5_trackpad_pixels_make_one_arrow_per_row() {
    let mut t = program(&["?1049h", "H"], 1.0);
    let row = t.at(0.0, 1.0).y - t.at(0.0, 0.0).y;
    let at = t.at(5.0, 5.0);
    for _ in 0..4 {
        let delta = ScrollDelta::Pixels {
            x: 0.0,
            y: -row / 2.0,
        };
        t.mouse(mouse::Event::WheelScrolled { delta }, at);
    }
    assert_received(&mut t, "^[[B^[[B");
}

#[test]
fn ca5_otherwise_the_wheel_moves_the_scrollback() {
    let mut t = sh("seq 1 5000; stty raw -echo; printf 'ready '; cat -v");
    t.wait_for("ready");
    assert_eq!(t.session.grid().row_text(0), "4978");
    t.wheel(1.0);
    assert_eq!(t.session.grid().row_text(0), "4975");
    t.wheel(-1.0);
    assert_eq!(t.session.grid().row_text(23), "ready", "nothing was sent");
}

/// The issue's example, at both scales.
#[test]
fn ca6_a_click_reaches_the_program_in_its_cell() {
    for scale in [1.0, 2.0] {
        let mut t = program(&["?1000h", "?1006h"], scale);
        t.press(Button::Left, t.at(9.5, 4.5));
        t.release(Button::Left, t.at(9.5, 4.5));
        assert_eq!(t.highlighted(), [] as [&str; 0]);
        assert_received(&mut t, "^[[<0;10;5M^[[<0;10;5m");
    }
}

/// Cells have a fractional width: the last column must not drift.
#[test]
fn ca6_the_last_cell_and_the_other_buttons() {
    let mut t = program(&["?1000h", "?1006h"], 1.0);
    t.press(Button::Right, t.at(79.1, 23.9));
    t.release(Button::Right, t.at(79.9, 23.1));
    t.press(Button::Middle, t.at(0.0, 0.0));
    t.release(Button::Middle, t.at(0.0, 0.0));
    assert_received(&mut t, "^[[<2;80;24M^[[<2;80;24m^[[<1;1;1M^[[<1;1;1m");
}

#[test]
fn ca6_a_drag_reaches_the_program_once_per_cell_and_selects_nothing() {
    let mut t = program(&["?1002h", "?1006h"], 1.0);
    // Without a button nothing is reported in this mode.
    t.move_to(t.at(3.5, 3.5));
    t.press(Button::Left, t.at(1.5, 1.5));
    t.move_to(t.at(2.2, 1.5));
    t.move_to(t.at(2.8, 1.5));
    // Outside the widget it goes to the nearest cell, and so does the release.
    t.move_to(t.at(2.5, 40.0));
    t.release(Button::Left, t.at(2.5, 40.0));
    assert_eq!(t.highlighted(), [] as [&str; 0]);
    assert_received(&mut t, "^[[<0;2;2M^[[<32;3;2M^[[<32;3;24M^[[<0;3;24m");
}

#[test]
fn ca6_a_program_that_asked_for_every_move_gets_them() {
    let mut t = program(&["?1003h", "?1006h"], 1.0);
    t.move_to(t.at(3.5, 3.5));
    t.move_to(t.at(3.5, -3.5));
    assert_received(&mut t, "^[[<35;4;4M");
}

#[test]
fn ca6_with_shift_a_drag_selects_and_the_program_gets_nothing() {
    let mut t = program(&["?1003h", "?1006h"], 1.0);
    t.modifiers(Modifiers::SHIFT);
    t.press(Button::Left, t.at(0.1, 0.5));
    // Released before the button: it is still the same selection.
    t.move_to(t.at(3.0, 0.5));
    t.modifiers(Modifiers::empty());
    t.move_to(t.at(4.9, 0.5));
    t.release(Button::Left, t.at(4.9, 0.5));
    assert_eq!(t.highlighted(), ["ready"]);
    assert_eq!(t.copy(), [Request::Write("ready".into())]);
    // A click for the program removes the selection.
    t.click(t.at(0.5, 0.5));
    assert_eq!(t.highlighted(), [] as [&str; 0]);
    assert_received(&mut t, "^[[<0;1;1M^[[<0;1;1m");
}

#[test]
fn ca6_the_click_that_focuses_the_terminal_counts_and_one_outside_does_not() {
    let mut t = program(&["?1000h", "?1006h"], 1.0);
    t.press(Button::Left, t.at(5.0, -3.0));
    t.release(Button::Left, t.at(5.0, 3.0));
    assert!(!t.session.is_focused(), "a click elsewhere takes the focus");
    t.click(t.at(0.5, 0.5));
    assert!(t.session.is_focused());
    assert_received(&mut t, "^[[<0;1;1M^[[<0;1;1m");
}
