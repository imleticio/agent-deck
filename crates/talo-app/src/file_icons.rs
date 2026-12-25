//! The icon of a file by its name, in its own colors: the tree of the files, what is searched in them and
//! the tab of the open one. They are those of `assets/file-icons`, published for hundreds of languages.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex, PoisonError};

use iced::Element;
use iced::widget::svg;

use crate::theme::Palette;

const ICONS: &str = include_str!("../assets/file-icons/icons.txt");
const NAMES: &str = include_str!("../assets/file-icons/names.txt");

/// The icons of a kind of file, on dark and on light.
type Pair = (&'static str, &'static str);

struct Kinds {
    /// By the whole name of the file, and by an end of it; `""` is any other.
    names: HashMap<&'static str, Pair>,
    ends: HashMap<&'static str, Pair>,
}

static KINDS: LazyLock<Kinds> = LazyLock::new(|| {
    let mut kinds = Kinds { names: HashMap::new(), ends: HashMap::new() };
    for line in NAMES.lines() {
        let mut parts = line.split('\t');
        if let (Some(kind), Some(name), Some(dark), Some(light)) =
            (parts.next(), parts.next(), parts.next(), parts.next())
        {
            let into = if kind == "name" { &mut kinds.names } else { &mut kinds.ends };
            into.insert(name, (dark, light));
        }
    }
    kinds
});

static SOURCES: LazyLock<HashMap<&'static str, &'static str>> =
    LazyLock::new(|| ICONS.lines().filter_map(|line| line.split_once('\t')).collect());

/// Every icon with its SVG.
pub fn all() -> impl Iterator<Item = (&'static str, &'static str)> {
    SOURCES.iter().map(|(name, source)| (*name, *source))
}

/// The icon of the file `name`: that of its whole name, or of its longest end that has one.
pub fn of(name: &str, dark: bool) -> &'static str {
    let name = name.to_lowercase();
    let ends = || {
        let dots = name.match_indices('.').map(|(at, _)| &name[at + 1..]);
        dots.chain([""]).find_map(|end| KINDS.ends.get(end))
    };
    let pair = KINDS.names.get(name.as_str()).or_else(ends);
    pair.map_or("", |(on_dark, on_light)| if dark { on_dark } else { on_light })
}

/// The drawing of the icon of `name`: read once, as a handle hashes its bytes.
pub(crate) fn handle(name: &str, p: &Palette) -> svg::Handle {
    static HANDLES: LazyLock<Mutex<HashMap<&'static str, svg::Handle>>> =
        LazyLock::new(Mutex::default);
    let icon = of(name, p.background.relative_luminance() < 0.5);
    let mut handles = HANDLES.lock().unwrap_or_else(PoisonError::into_inner);
    let handle = handles.entry(icon).or_insert_with(|| {
        let source = SOURCES.get(icon).copied().unwrap_or_default();
        svg::Handle::from_memory(source.as_bytes())
    });
    handle.clone()
}

/// The icon of the file `name`, `size` points square.
pub(crate) fn file_icon<'a, Message: 'a>(
    name: &str,
    size: f32,
    p: &Palette,
) -> Element<'a, Message> {
    svg(handle(name, p)).width(size).height(size).into()
}
