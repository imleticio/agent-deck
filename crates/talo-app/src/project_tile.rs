//! What tells a project from the others at a glance: the icon of its repository or, without one, its
//! letter on a color of its own. Nothing of it is stored.

use std::fs::File;
use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};

use iced::widget::{container, image, text};
use iced::{Center, Color, ContentFit, Element, Fill};
use resvg::{tiny_skia, usvg};

use crate::plain_svg::{is_plain, is_within};
use crate::theme::{Mode, Palette};
use crate::{Message, semibold, styles};

/// Its side.
pub const SIZE: f32 = 18.0;

/// The side of an icon that does not fill the circle: what fits in it, about.
const INSIDE: f32 = 12.0;

/// Where a repository usually has its icon, the first ones first.
const FOLDERS: [&str; 8] = [
    "",
    "public",
    "static",
    "app",
    "src/app",
    "assets",
    "src-tauri/icons",
    ".github",
];
const NAMES: [&str; 5] = ["favicon", "icon", "logo", "app-icon", "apple-touch-icon"];
const KINDS: [&str; 4] = ["svg", "png", "webp", "ico"];

/// The most an icon may take: in the disk and as an image, and its side. What a drawing may ask for is
/// in `plain_svg`.
const MAX_BYTES: u64 = 2 * 1024 * 1024;
const MAX_SIDE: u32 = 2048;
const MAX_MEMORY: u64 = 32 * 1024 * 1024;

/// The side it is kept with: three pixels for each point.
const PIXELS: u32 = 60;

/// Hues of the projects without an icon: 20 degrees or more from those of a thread's state.
const HUES: [f32; 8] = [68.0, 92.0, 118.0, 187.0, 268.0, 288.0, 308.0, 330.0];

/// Two hues closer than this look the same in a small circle.
const ALIKE: f32 = 40.0;

/// The icon of a repository, ready to be drawn.
#[derive(Debug, Clone)]
pub struct Art {
    pub handle: image::Handle,
    /// How light it is, 0 to 1, if it does not fill a circle: it needs something behind.
    pub light: Option<f32>,
}

/// The letter of a project: the first letter or digit of its name.
pub fn letter(name: &str) -> String {
    let first = name.chars().find(|letter| letter.is_alphanumeric());
    first.map_or_else(
        || "#".to_owned(),
        |first| first.to_uppercase().take(1).collect(),
    )
}

/// The color a project has if no other has it ([`hues`]), always the same for its id.
pub fn hue(id: &str) -> f32 {
    // FNV-1a: the standard library's hash may change with its version.
    let hash = id.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    });
    // Mixed, as ids that differ little would share it.
    let hash = (hash ^ (hash >> 33)).wrapping_mul(0xff51_afd7_ed55_8ccd);
    HUES[((hash >> 33) % HUES.len() as u64) as usize]
}

/// The hue of each project, in the order they were added: its own, or if one before has one that looks
/// like it, the most unlike those in use. After each 8 projects all are free again. One more project
/// changes none of the ones before.
pub fn hues<'a>(ids: impl IntoIterator<Item = &'a str>) -> Vec<f32> {
    let mut hues: Vec<f32> = Vec::new();
    for id in ids {
        let used = &hues[hues.len() / HUES.len() * HUES.len()..];
        let alone = |hue: f32| {
            let apart = used.iter().map(|used| (hue - used).abs());
            apart.map(|it| it.min(360.0 - it)).fold(f32::MAX, f32::min)
        };
        let own = hue(id);
        let other = || {
            HUES.into_iter()
                .max_by(|a, b| alone(*a).total_cmp(&alone(*b)))
        };
        let alike = alone(own) < ALIKE;
        hues.push(alike.then(other).flatten().unwrap_or(own));
    }
    hues
}

/// The tile and the letter of `hue`.
pub fn colors(hue: f32, mode: Mode) -> (Color, Color) {
    match mode {
        Mode::Dark => (hsl(hue, 0.45, 0.20), hsl(hue, 0.70, 0.80)),
        Mode::Light => (hsl(hue, 0.50, 0.87), hsl(hue, 0.70, 0.24)),
    }
}

fn hsl(hue: f32, saturation: f32, lightness: f32) -> Color {
    let reach = saturation * lightness.min(1.0 - lightness);
    let channel = |offset: f32| {
        let place = (offset + hue / 30.0) % 12.0;
        lightness - reach * (place - 3.0).min(9.0 - place).clamp(-1.0, 1.0)
    };
    Color::from_rgb(channel(0.0), channel(8.0), channel(4.0))
}

/// What the circle of a project shows.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Tile<'a> {
    Icon(&'a Art),
    /// Of the project with this name, in its hue.
    Letter {
        hue: f32,
        name: &'a str,
    },
    /// Its folder is gone.
    Gone {
        name: &'a str,
    },
}

/// The circle, without its ring.
pub(crate) fn view<'a>(p: &Palette, mode: Mode, tile: Tile<'_>) -> Element<'a, Message> {
    let circle = |content: Element<'a, Message>, color: Option<Color>| {
        let look = move |_: &iced::Theme| container::Style {
            background: color.map(Into::into),
            border: iced::border::rounded(SIZE / 2.0),
            ..Default::default()
        };
        container(content).center(SIZE).style(look).into()
    };
    let (name, (color, ink)) = match tile {
        Tile::Icon(art) => {
            let picture = image(art.handle.clone());
            let Some(light) = art.light else {
                let whole = picture.content_fit(ContentFit::Cover);
                let whole = whole.width(SIZE).height(SIZE).border_radius(SIZE / 2.0);
                return circle(whole.into(), None);
            };
            let behind = match mode {
                Mode::Dark if light < 0.25 => Color::from_rgb8(0xf0, 0xf0, 0xf2),
                Mode::Light if light > 0.6 => Color::from_rgb8(0x1c, 0x1c, 0x1c),
                _ => p.muted,
            };
            let part = picture.content_fit(ContentFit::Contain);
            return circle(part.width(INSIDE).height(INSIDE).into(), Some(behind));
        }
        Tile::Letter { hue, name } => (name, colors(hue, mode)),
        Tile::Gone { name } => (
            name,
            (p.muted, styles::mix(p.muted, p.muted_foreground, 0.75)),
        ),
    };
    let letter = text(letter(name)).size(10).font(semibold()).color(ink);
    circle(
        container(letter.align_x(Center)).center(Fill).into(),
        Some(color),
    )
}

/// The icon of the repository at `root`, if it has one that can be drawn. It reads the disk: not in the
/// window's thread.
pub fn find(root: &Path) -> Option<Art> {
    let root = root.canonicalize().ok()?;
    let folders = FOLDERS.iter().map(|folder| root.join(folder));
    let folders = folders.filter(|folder| folder.is_dir());
    let paths = folders.flat_map(|folder| {
        let names = NAMES
            .iter()
            .flat_map(|name| KINDS.map(|kind| format!("{name}.{kind}")));
        names
            .map(move |name| folder.join(name))
            .collect::<Vec<PathBuf>>()
    });
    paths.into_iter().find_map(|path| {
        // Where it really is: a link may leave the repository.
        let path = path.canonicalize().ok()?;
        (path.starts_with(&root) && path.is_file()).then(|| read(&path))?
    })
}

fn read(path: &Path) -> Option<Art> {
    let mut bytes = Vec::new();
    File::open(path)
        .ok()?
        .take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() as u64 > MAX_BYTES {
        return None;
    }
    let is = |kind: &str| path.extension().is_some_and(|extension| extension == kind);
    let picture = if is("svg") {
        // usvg and resvg do sums with the numbers that it says, and may not expect some of them.
        std::panic::catch_unwind(|| draw(&bytes)).ok()??
    } else if is("ico") {
        decode(png_in(&bytes)?)?
    } else {
        decode(&bytes)?
    };
    let (width, height) = picture.dimensions();
    // The name of a product, and not an icon: nothing of it could be read.
    if width.max(height) > 2 * width.min(height) {
        return None;
    }
    let picture = trimmed(&picture)?;
    let (width, height) = picture.dimensions();
    Some(Art {
        light: lightness(&picture),
        handle: image::Handle::from_rgba(width, height, picture.into_raw()),
    })
}

fn decode(bytes: &[u8]) -> Option<::image::RgbaImage> {
    let mut reader = ::image::ImageReader::new(Cursor::new(bytes));
    let mut limits = ::image::Limits::default();
    limits.max_image_width = Some(MAX_SIDE);
    limits.max_image_height = Some(MAX_SIDE);
    limits.max_alloc = Some(MAX_MEMORY);
    reader.limits(limits);
    let picture = reader.with_guessed_format().ok()?.decode().ok()?;
    let small = picture.width().max(picture.height()) <= PIXELS;
    let picture = if small {
        picture
    } else {
        picture.thumbnail(PIXELS, PIXELS)
    };
    Some(picture.into_rgba8())
}

/// The largest PNG in a `.ico`. The other pictures it may have are not a format the app reads.
fn png_in(ico: &[u8]) -> Option<&[u8]> {
    let entries = ico.strip_prefix(&[0, 0, 1, 0])?.get(2..)?;
    let count = usize::from(u16::from_le_bytes([ico[4], ico[5]]));
    let number = |entry: &[u8], at: usize| {
        let bytes = entry[at..at + 4].try_into().expect("four bytes");
        usize::try_from(u32::from_le_bytes(bytes)).ok()
    };
    let pictures = entries
        .as_chunks::<16>()
        .0
        .iter()
        .take(count)
        .filter_map(|entry| {
            let start = number(entry, 12)?;
            ico.get(start..start.checked_add(number(entry, 8)?)?)
        });
    pictures
        .filter(|picture| picture.starts_with(b"\x89PNG"))
        .max_by_key(|png| png.len())
}

/// A drawing in pixels, if it is a plain one. It can load nothing: neither a file nor a picture inside
/// it.
fn draw(svg: &[u8]) -> Option<::image::RgbaImage> {
    let source = std::str::from_utf8(svg).ok()?;
    if !is_plain(source) {
        return None;
    }
    let options = usvg::Options {
        image_href_resolver: usvg::ImageHrefResolver {
            resolve_data: Box::new(|_, _, _| None),
            resolve_string: Box::new(|_, _| None),
        },
        ..Default::default()
    };
    let tree = usvg::Tree::from_str(source, &options).ok()?;
    if !is_within(&tree) {
        return None;
    }
    let size = tree.size();
    let scale = PIXELS as f32 / size.width().max(size.height());
    let side = |length: f32| ((length * scale).round() as u32).max(1);
    let mut pixels = tiny_skia::Pixmap::new(side(size.width()), side(size.height()))?;
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(scale, scale),
        &mut pixels.as_mut(),
    );
    let (width, height) = (pixels.width(), pixels.height());
    let straight = pixels.pixels().iter().flat_map(|pixel| {
        let color = pixel.demultiply();
        [color.red(), color.green(), color.blue(), color.alpha()]
    });
    ::image::RgbaImage::from_raw(width, height, straight.collect())
}

/// `picture` without the empty margins an app's icon has; `None` if nothing is drawn in it.
fn trimmed(picture: &::image::RgbaImage) -> Option<::image::RgbaImage> {
    let drawn = picture
        .enumerate_pixels()
        .filter(|(_, _, pixel)| pixel[3] > 25);
    let edges = drawn.fold(None, |edges, (x, y, _)| {
        let (left, top, right, bottom) = edges.unwrap_or((x, y, x, y));
        Some((left.min(x), top.min(y), right.max(x), bottom.max(y)))
    });
    let (left, top, right, bottom) = edges?;
    let (width, height) = (right - left + 1, bottom - top + 1);
    Some(::image::imageops::crop_imm(picture, left, top, width, height).to_image())
}

/// How light `picture` is, if a circle cut from its middle would not be full.
fn lightness(picture: &::image::RgbaImage) -> Option<f32> {
    let half = |side: u32| side as f32 / 2.0;
    let (across, down) = (half(picture.width()), half(picture.height()));
    let radius = across.min(down);
    let (mut area, mut inside, mut drawn, mut light) = (0.0, 0.0, 0.0, 0.0);
    for (x, y, pixel) in picture.enumerate_pixels() {
        let [red, green, blue, alpha] = pixel.0.map(|channel| f32::from(channel) / 255.0);
        drawn += alpha;
        light += alpha * (0.2126 * red + 0.7152 * green + 0.0722 * blue);
        // Not its edge, which is soft.
        if (x as f32 + 0.5 - across).hypot(y as f32 + 0.5 - down) < radius - 1.0 {
            area += 1.0;
            inside += alpha;
        }
    }
    (inside < 0.97 * area).then(|| light / drawn.max(1.0))
}
