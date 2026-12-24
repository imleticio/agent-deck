//! Whether an SVG that a repository brings is safe to draw. usvg goes into what is nested by calling
//! itself, and a few lines can ask for millions of shapes; so before it sees the file, it is read once,
//! from start to end, and only plain shapes pass. What passes costs little, whatever it says.

use resvg::usvg;

/// How long it may be: icons are much shorter, and crossing lines cost the square of how many they are.
const MAX_BYTES: usize = 64 * 1024;
/// One in another. Each level takes stack in usvg and maybe a layer in resvg.
const MAX_DEPTH: usize = 16;
const MAX_ELEMENTS: usize = 512;
/// Each use of a clip draws all of it again. There are no clips of clips.
const MAX_CLIPPED: usize = 4;
/// Each rule is tried on each element.
const MAX_CSS: usize = 4 * 1024;

/// No number is further from 0: curves are cut in as many pieces as they are long.
const MAX_NUMBER: f64 = 20_000.0;
/// How many times its own size a drawing may reach, by its transforms.
const MAX_REACH: f32 = 8.0;

/// The elements that pass, whatever their prefix. None draws another one again.
const ELEMENTS: [&str; 17] = [
    "svg",
    "g",
    "defs",
    "title",
    "desc",
    "style",
    "path",
    "rect",
    "circle",
    "ellipse",
    "line",
    "polyline",
    "polygon",
    "linearGradient",
    "radialGradient",
    "stop",
    "clipPath",
];

/// What does not pass as an attribute, nor anywhere in CSS: it draws something else or, with dashes,
/// too many pieces. `clip-path` passes as an attribute only, where its uses are counted.
const PROPERTIES: [&str; 4] = ["mask", "filter", "marker", "dasharray"];

pub(crate) fn is_plain(svg: &str) -> bool {
    svg.len() <= MAX_BYTES && read(svg.trim_start_matches('\u{feff}')).is_some()
}

/// Whether nothing in `drawing`, which was plain, is much larger than it. `resvg` takes minutes with a line
/// that a transform makes long and wide. What clips is only filled, which is soon done.
pub(crate) fn is_within(drawing: &usvg::Tree) -> bool {
    let size = drawing.size();
    let most = size.width().max(size.height()) * MAX_REACH;
    let mut groups = vec![drawing.root()];
    while let Some(group) = groups.pop() {
        for node in group.children() {
            match node {
                usvg::Node::Group(group) => groups.push(group),
                _ => {
                    let reach = node.abs_stroke_bounding_box();
                    let edges = [reach.left(), reach.top(), reach.right(), reach.bottom()];
                    if !edges.iter().all(|edge| edge.abs() <= most) {
                        return false;
                    }
                }
            }
        }
    }
    true
}

/// `None` at the first thing that does not pass.
fn read(svg: &str) -> Option<()> {
    let mut rest = svg;
    // The names as written: what closes must be what was opened.
    let mut open: Vec<&str> = Vec::new();
    let (mut elements, mut clipped, mut css) = (0, 0, 0);
    let mut ended = false;
    // Whether the CSS of this `<style>` was read.
    let mut styled = false;
    while !rest.is_empty() {
        let (before, tag) = rest.split_at(rest.find('<').unwrap_or(rest.len()));
        let in_style = open.last().is_some_and(|name| local(name) == "style");
        is_text(before)?;
        if in_style {
            css += before.len();
            is_only_css(before, &mut styled)?;
        } else if open.is_empty() && !before.trim().is_empty() {
            return None;
        }
        if tag.is_empty() {
            break;
        }
        if in_style && !["</", "<![CDATA["].iter().any(|next| tag.starts_with(next)) {
            return None;
        }
        if let Some(comment) = tag.strip_prefix("<!--") {
            rest = comment.split_once("-->")?.1;
        } else if let Some(instruction) = tag.strip_prefix("<?") {
            rest = instruction.split_once("?>")?.1;
        } else if let Some(data) = tag.strip_prefix("<![CDATA[") {
            let (data, after) = data.split_once("]]>")?;
            if in_style {
                css += data.len();
                is_only_css(data, &mut styled)?;
            }
            rest = after;
        } else if let Some(close) = tag.strip_prefix("</") {
            let (name, after) = close.split_once('>')?;
            (open.pop()? == name.trim_end()).then_some(())?;
            ended = open.is_empty();
            rest = after;
        } else {
            // Also `<!DOCTYPE` and its entities end here: that is no name.
            let mut element = Element::read(&tag[1..])?;
            let name = local(element.name);
            elements += 1;
            let first = open.is_empty();
            if ended
                || first != (name == "svg")
                || !ELEMENTS.contains(&name)
                || elements > MAX_ELEMENTS
                || open.len() >= MAX_DEPTH
            {
                return None;
            }
            let in_clip = name == "clipPath" || open.iter().any(|name| local(name) == "clipPath");
            while let Some((attribute, value)) = element.attribute()? {
                is_text(value)?;
                match local(attribute) {
                    // To the stops of another gradient, which usvg follows without calling itself.
                    "href" if name.ends_with("Gradient") && value.starts_with('#') => {}
                    "href" => return None,
                    "style" => {
                        css += value.len();
                        is_css(value)?;
                    }
                    "clip-path" => {
                        clipped += 1;
                        (!in_clip && clipped <= MAX_CLIPPED).then_some(())?;
                    }
                    "id" | "class" | "version" => {}
                    other => {
                        is_property(other)?;
                        // A prefix may begin like these.
                        let is_name = attribute == "xmlns" || attribute.starts_with("xmlns:");
                        if !is_name && !other.starts_with("data-") {
                            has_numbers_within(value)?;
                        }
                    }
                }
            }
            styled = false;
            rest = element.rest;
            if element.closed {
                ended = first;
            } else {
                open.push(element.name);
            }
        }
        (css <= MAX_CSS).then_some(())?;
    }
    ended.then_some(())
}

/// A name without its prefix.
fn local(name: &str) -> &str {
    name.rsplit(':').next().unwrap_or(name)
}

/// Letters written as numbers would hide what is read here, and entities may be anything.
fn is_text(text: &str) -> Option<()> {
    let known = ["amp;", "lt;", "gt;", "quot;", "apos;"];
    let mut references = text.split('&').skip(1);
    references
        .all(|after| known.iter().any(|name| after.starts_with(name)))
        .then_some(())
}

fn is_property(name: &str) -> Option<()> {
    let name = name.to_ascii_lowercase();
    (!PROPERTIES.iter().any(|property| name.contains(property))).then_some(())
}

/// The CSS of a `<style>` is in one piece, maybe between blanks: usvg joins the pieces, and a word in two
/// would not be seen here.
fn is_only_css(piece: &str, styled: &mut bool) -> Option<()> {
    if piece.trim_ascii().is_empty() {
        return Some(());
    }
    (!std::mem::replace(styled, true)).then_some(())?;
    is_css(piece)
}

fn is_css(css: &str) -> Option<()> {
    // `\6d ask` is `mask` too, and `@import` loads.
    let hides = css.contains(['\\', '@']) || css.to_ascii_lowercase().contains("clip-path");
    (!hides).then_some(())?;
    has_numbers_within(css)?;
    is_property(css)
}

/// The numbers may be next to each other, as in `M1-2.5.5e3`. The ones after a `#` are a color or a name.
fn has_numbers_within(text: &str) -> Option<()> {
    let bytes = text.as_bytes();
    let digits = |mut at: usize| {
        while bytes.get(at).is_some_and(u8::is_ascii_digit) {
            at += 1;
        }
        at
    };
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] == b'#' {
            at += 1;
            while bytes.get(at).is_some_and(u8::is_ascii_alphanumeric) {
                at += 1;
            }
            continue;
        }
        let whole = digits(at);
        let mut end = whole;
        if bytes.get(whole) == Some(&b'.') {
            end = digits(whole + 1);
        }
        if end == at || end == at + 1 && whole == at {
            at += 1;
            continue;
        }
        if matches!(bytes.get(end), Some(b'e' | b'E')) {
            let sign = matches!(bytes.get(end + 1), Some(b'+' | b'-'));
            let first = end + 1 + usize::from(sign);
            let last = digits(first);
            end = if last > first { last } else { end };
        }
        let number: f64 = text[at..end].parse().ok()?;
        (number <= MAX_NUMBER).then_some(())?;
        at = end;
    }
    Some(())
}

/// An element that is being read, after its `<`.
struct Element<'a> {
    name: &'a str,
    rest: &'a str,
    /// Nothing is in it: `<path/>`.
    closed: bool,
}

impl<'a> Element<'a> {
    fn read(tag: &'a str) -> Option<Self> {
        let end = tag.find(|it: char| it.is_ascii_whitespace() || it == '/' || it == '>')?;
        let (name, rest) = tag.split_at(end);
        (!name.is_empty()).then_some(Self {
            name,
            rest,
            closed: false,
        })
    }

    /// The next one, `Some(None)` after the last, or `None` if it is not written as it should.
    #[allow(clippy::option_option)]
    fn attribute(&mut self) -> Option<Option<(&'a str, &'a str)>> {
        let rest = self.rest.trim_ascii_start();
        self.closed = rest.starts_with("/>");
        if let Some(after) = rest.strip_prefix("/>").or_else(|| rest.strip_prefix('>')) {
            self.rest = after;
            return Some(None);
        }
        let (name, rest) = rest.split_once('=')?;
        let rest = rest.trim_ascii_start();
        let quote = rest.chars().next().filter(|it| matches!(it, '"' | '\''))?;
        let (value, rest) = rest[1..].split_once(quote)?;
        let name = name.trim_ascii_end();
        let odd = |it: char| it.is_ascii_whitespace() || matches!(it, '<' | '>' | '"' | '\'' | '/');
        if name.is_empty() || name.contains(odd) || value.contains('<') {
            return None;
        }
        self.rest = rest;
        Some(Some((name, value)))
    }
}
