//! The fonts a reply is drawn in, as the text layout of iced chooses them.

use std::sync::Arc;

use iced::advanced::graphics::text::{Paragraph, font_system};
use iced::advanced::text::{Paragraph as _, Shaping, Text, Wrapping};
use iced::widget::markdown;
use iced::{Font, Pixels, Size, alignment};
use talo_app::{fonts, markdown_settings, theme};

/// Each letter of `reply` as drawn, with its family and its width.
fn drawn(reply: &str) -> Vec<(String, String, f32)> {
    fonts::install();
    let items: Vec<_> = markdown::parse(reply).collect();
    let [markdown::Item::Paragraph(text)] = &items[..] else {
        panic!("one paragraph: {items:?}");
    };
    let settings = markdown_settings(theme::Mode::Dark.palette());
    let spans = fonts::spans(text, settings.style);
    let paragraph = Paragraph::with_spans(Text {
        content: &spans[..],
        bounds: Size::new(700.0, 400.0),
        size: Pixels(14.0),
        line_height: Default::default(),
        font: Font::DEFAULT,
        align_x: Default::default(),
        align_y: alignment::Vertical::Top,
        shaping: Shaping::default(),
        wrapping: Wrapping::Word,
    });
    let mut fonts = font_system().write().unwrap();
    let mut letters = Vec::new();
    for run in paragraph.buffer().layout_runs() {
        for glyph in run.glyphs {
            let face = fonts.raw().db().face(glyph.font_id).unwrap();
            let letter = run.text[glyph.start..glyph.end].to_owned();
            letters.push((letter, face.families[0].0.clone(), glyph.w));
        }
    }
    letters
}

fn family<'a>(letters: &'a [(String, String, f32)], letter: &str) -> &'a str {
    let found = letters.iter().find(|(each, _, _)| each == letter);
    &found.unwrap_or_else(|| panic!("{letter} in {letters:?}")).1
}

#[test]
fn bold_text_is_in_the_family_of_the_rest() {
    let letters = drawn("plain **BOLD** *slanted*");
    assert_eq!(family(&letters, "B"), family(&letters, "p"));
    // Bold: wider than the same letters without it.
    let width = |reply| drawn(reply).iter().map(|(_, _, width)| width).sum::<f32>();
    assert!(width("**BOLD**") > width("BOLD"));
    if cfg!(target_os = "macos") {
        assert_eq!(family(&letters, "B"), "System Font");
    }
}

#[test]
fn what_touches_inline_code_is_not_in_the_font_of_the_code() {
    let letters = drawn("see `CODE`. Then (`MORE`), **BOLD**: end");
    let text = family(&letters, "s").to_owned();
    let code = family(&letters, "C").to_owned();
    assert_ne!(text, code);
    for letter in [".", "(", ")", ","] {
        assert_eq!(family(&letters, letter), text, "{letter}");
    }
    assert_eq!(family(&letters, "M"), code);
    // What keeps the fonts apart is not seen.
    let joined: f32 = letters
        .iter()
        .filter(|(letter, _, _)| letter.contains('\u{2060}'))
        .map(|(_, _, width)| width)
        .sum();
    assert_eq!(joined, 0.0, "{letters:?}");
}

#[test]
fn a_line_still_breaks_where_it_could() {
    let text = |reply: &str| {
        let items: Vec<_> = markdown::parse(reply).collect();
        let [markdown::Item::Paragraph(text)] = &items[..] else {
            panic!("one paragraph");
        };
        let style = markdown_settings(theme::Mode::Dark.palette()).style;
        let spans: Arc<[_]> = fonts::spans(text, style);
        spans
            .iter()
            .map(|span| span.text.to_string())
            .collect::<String>()
    };
    assert_eq!(text("a `b` c/`d`"), "a b c/d");
    assert_eq!(text("`b`."), "b\u{2060}.");
}
