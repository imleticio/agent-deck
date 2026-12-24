//! What iced's text needs to draw a reply in one family. Its text layout (cosmic-text 0.15) goes
//! wrong in two ways with what macOS has.
//!
//! - The default family, `Open Sans`, is not on a Mac, so another one is looked for among those with
//!   **exactly** the weight asked for. The system's one is a single variable file listed as Regular:
//!   it is skipped for bold text, and the next one with a Bold is Menlo, which is monospaced.
//! - A word in ASCII is drawn whole in the font of its first letter, also if it changes inside: the
//!   `.` after inline code was monospaced too.

use std::sync::{Arc, Once};

use iced::advanced::graphics::text::cosmic_text::fontdb::{FaceInfo, Weight};
use iced::advanced::graphics::text::font_system;
use iced::widget::markdown;
use iced::widget::text::Span;

/// The system's family, as cosmic-text looks for it.
const SYSTEM: &str = ".SF NS";

/// The weights the app draws besides Regular.
const WEIGHTS: [Weight; 3] = [Weight::MEDIUM, Weight::SEMIBOLD, Weight::BOLD];

/// It joins two letters without a break, takes no room, and is not ASCII, so its word is drawn font
/// by font.
const JOINER: char = '\u{2060}';

/// Lists the system's font with the other weights it has. Only the first call does it, and nothing
/// where that font is not. Slow: the first use of the fonts reads all of them.
pub fn install() {
    static INSTALLED: Once = Once::new();
    INSTALLED.call_once(|| {
        let mut fonts = font_system().write().expect("the fonts are not in use");
        let fonts = fonts.raw().db_mut();
        let system: Vec<FaceInfo> = fonts
            .faces()
            .filter(|face| face.families.iter().any(|(family, _)| family == SYSTEM))
            .cloned()
            .collect();
        for weight in WEIGHTS {
            if system.iter().any(|face| face.weight == weight) {
                continue;
            }
            for face in system.iter().filter(|face| face.weight == Weight::NORMAL) {
                fonts.push_face_info(FaceInfo {
                    weight,
                    ..face.clone()
                });
            }
        }
    });
}

/// The spans of a text of a reply, each one drawn in its own font also where a word has two.
pub fn spans(text: &markdown::Text, style: markdown::Style) -> Arc<[Span<'static, markdown::Uri>]> {
    let spans = text.spans(style);
    let cut: Vec<bool> =
        std::iter::once(false)
            .chain(spans.windows(2).map(|pair| {
                pair[0].font != pair[1].font && is_one_word(&pair[0].text, &pair[1].text)
            }))
            .collect();
    if !cut.contains(&true) {
        return spans;
    }
    let join = |(span, cut): (&Span<'static, markdown::Uri>, bool)| {
        let mut span = span.clone();
        if cut {
            span.text = format!("{JOINER}{}", span.text).into();
        }
        span
    };
    spans.iter().zip(cut).map(join).collect()
}

/// Whether no line can break between `before` and `after`, both in ASCII. A joiner anywhere else
/// would take away a place to break.
fn is_one_word(before: &str, after: &str) -> bool {
    let (Some(last), Some(first)) = (before.chars().next_back(), after.chars().next()) else {
        return false;
    };
    let joins = |letter: char| letter.is_ascii() && !letter.is_ascii_whitespace();
    joins(last) && joins(first) && !"-/|?!}".contains(last)
}
