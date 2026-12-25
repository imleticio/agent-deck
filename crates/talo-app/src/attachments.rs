//! The images of the message field and of the messages (HU #48).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use iced::futures::{StreamExt, stream};
use iced::widget::image::Handle;
use iced::widget::{button, column, container, mouse_area, row, stack, text, tooltip};
use iced::{Element, Size, Task, mouse};
use talo_core::services::images::{self, INVALID, Image, MAX_IMAGES, UNSUPPORTED, too_many};

use crate::icons::{Icon, icon};
use crate::viewer::{self, What};
use crate::{App, Chat, Message, Screen, motion, off_thread, pasteboard, styles};

/// The tooltip of the button that chooses images.
pub const ATTACH: &str = "Attach images";

/// The side of a thumbnail in the message field.
const SMALL: f32 = 56.0;
const SQUARE: Size = Size::new(SMALL, SMALL);
/// The most that an image takes in a message, alone and with others.
const ALONE: Size = Size::new(300.0, 300.0);
const AMONG: Size = Size::new(200.0, 140.0);
/// The least: one much longer than high is cut.
const LEAST: f32 = 40.0;
/// The most pixels of a side of a preview: `ALONE` on a Retina screen.
const PREVIEW: u32 = 600;
/// The same of the whole image, on screen; what is sent may have more.
const WHOLE: u32 = 4096;
/// The most pixels of a side that the agent takes.
const SENT: u32 = 8000;

/// Files dropped together come one by one: what they say stays together.
const TOGETHER: Duration = Duration::from_secs(1);

#[derive(Debug, Clone)]
pub enum Event {
    /// Cmd+V with images in the clipboard.
    Paste,
    /// The button: opens the file picker.
    Pick,
    /// It closed; empty if it was cancelled.
    Picked(Vec<PathBuf>),
    /// A file was dropped on the window.
    Dropped(PathBuf),
    /// The images for the message field of a thread (`None`: the draft) were read.
    Read {
        place: Option<String>,
        images: Vec<Result<Attached, String>>,
    },
    /// The `×` of a thumbnail.
    Remove(u64),
    /// The thumbnails of a message that was loaded, by its place in its thread.
    Loaded {
        conversation_id: String,
        sequence: i64,
        previews: Vec<Option<Handle>>,
    },
}

/// Where the whole image is.
#[derive(Debug, Clone)]
pub(crate) enum Origin {
    Sent(Image),
    File(PathBuf),
}

/// An image as it is seen.
#[derive(Debug, Clone)]
pub struct Picture {
    /// In pixels, as it is seen: a photo may be stored on its side.
    pub(crate) size: Size,
    /// `None` until it is loaded.
    pub(crate) preview: Option<Handle>,
    pub(crate) origin: Origin,
}

impl Picture {
    pub fn is_loaded(&self) -> bool {
        self.preview.is_some()
    }

    fn image(&self) -> Option<(Handle, Size)> {
        self.preview.clone().map(|preview| (preview, self.size))
    }

    /// The size it is seen at, in points.
    fn shown(&self, most: Size) -> Size {
        let Size { width, height } = self.size;
        let scale = (most.width / width).min(most.height / height).min(1.0);
        Size::new((width * scale).max(LEAST), (height * scale).max(LEAST))
    }
}

/// Where an image comes from.
#[derive(Debug, Clone)]
pub enum Source {
    File(PathBuf),
    Png(Vec<u8>),
    Tiff(Vec<u8>),
}

/// An image of a message not sent yet.
#[derive(Debug, Clone)]
pub struct Attached {
    id: u64,
    image: Image,
    picture: Picture,
    /// When it came, for its motion.
    since: Instant,
}

/// What a message is sent with, given back if it fails.
#[derive(Debug, Clone, Default)]
pub(crate) struct Outgoing {
    pub text: String,
    pub images: Vec<Attached>,
}

impl Outgoing {
    /// Only `text`.
    pub fn text(text: String) -> Self {
        Self {
            text,
            images: Vec::new(),
        }
    }

    pub fn images(&self) -> Vec<Image> {
        self.images.iter().map(|attached| attached.image.clone()).collect()
    }

    pub fn pictures(&self) -> Vec<Picture> {
        self.images.iter().map(|attached| attached.picture.clone()).collect()
    }
}

#[derive(Default)]
pub(crate) struct Attachments {
    /// Those of the message field.
    open: Vec<Attached>,
    /// Those of what is not open, as `App::unsent`.
    kept: HashMap<Option<String>, Vec<Attached>>,
    /// How many times images are being read for each one.
    reading: HashMap<Option<String>, usize>,
    /// Why some were not attached to what is open.
    notices: Vec<String>,
    noticed: Option<Instant>,
    /// What was last there, while its place folds.
    left: (Vec<Picture>, Vec<String>),
    picking: bool,
    next: u64,
}

impl Attachments {
    pub fn is_empty(&self) -> bool {
        self.open.is_empty()
    }

    /// The one of the message field with `id`.
    pub fn picture(&self, id: u64) -> Option<&Picture> {
        let found = self.open.iter().find(|attached| attached.id == id);
        found.map(|attached| &attached.picture)
    }

    /// Takes the images of the message field.
    pub fn take(&mut self) -> Vec<Attached> {
        self.leave();
        self.notices.clear();
        std::mem::take(&mut self.open)
    }

    fn leave(&mut self) {
        if !self.open.is_empty() || !self.notices.is_empty() {
            let pictures = self.open.iter().map(|attached| attached.picture.clone());
            self.left = (pictures.collect(), self.notices.clone());
        }
    }

    pub fn clear_notices(&mut self) {
        if !self.notices.is_empty() {
            self.leave();
            self.notices.clear();
        }
    }

    /// Keeps `images` for when `place` is shown.
    pub fn keep(&mut self, place: Option<String>, images: Vec<Attached>) {
        if !images.is_empty() {
            self.kept.insert(place, images);
        }
    }

    pub fn take_kept(&mut self, place: &Option<String>) -> Vec<Attached> {
        self.kept.remove(place).unwrap_or_default()
    }

    pub fn show(&mut self, place: &Option<String>) {
        self.open = self.take_kept(place);
        self.notices.clear();
        // Another field: nothing folds in it.
        self.left = Default::default();
    }

    pub fn forget(&mut self, id: &str) {
        let place = Some(id.to_owned());
        self.kept.remove(&place);
        self.reading.remove(&place);
    }

    fn notice(&mut self, notice: String) {
        if !self.notices.contains(&notice) {
            self.notices.push(notice);
        }
        self.noticed = Some(Instant::now());
    }
}

/// Whether the name of `path` is that of an image that can be attached.
pub(crate) fn is_image(path: &Path) -> bool {
    let extension = path.extension().and_then(|found| found.to_str());
    let extension = extension.unwrap_or_default().to_ascii_lowercase();
    ["png", "jpg", "jpeg", "gif", "webp"].contains(&extension.as_str())
}

/// An image that is being read, and how it has to be turned to be seen.
fn open<'a>(
    bytes: impl std::io::BufRead + std::io::Seek + 'a,
) -> Option<(impl image::ImageDecoder + 'a, image::metadata::Orientation)> {
    use image::ImageDecoder;
    let reader = image::ImageReader::new(bytes).with_guessed_format().ok()?;
    let mut decoder = reader.into_decoder().ok()?;
    let turned = decoder.orientation().ok()?;
    Some((decoder, turned))
}

fn pixels(bytes: &[u8]) -> Option<image::DynamicImage> {
    let (decoder, turned) = open(std::io::Cursor::new(bytes))?;
    let mut whole = image::DynamicImage::from_decoder(decoder).ok()?;
    whole.apply_orientation(turned);
    Some(whole)
}

/// The size of the image in `file`, of which only the start is read.
fn measure(file: &Path) -> Option<Size> {
    use image::ImageDecoder;
    use image::metadata::Orientation::{Rotate90, Rotate90FlipH, Rotate270, Rotate270FlipH};
    let (decoder, turned) = open(std::io::BufReader::new(std::fs::File::open(file).ok()?))?;
    let (width, height) = decoder.dimensions();
    let on_its_side = matches!(turned, Rotate90 | Rotate270 | Rotate90FlipH | Rotate270FlipH);
    let (width, height) = if on_its_side { (height, width) } else { (width, height) };
    (width > 0 && height > 0).then(|| Size::new(width as f32, height as f32))
}

/// `image` with no side longer than `most`; a smaller one stays as it is.
fn within(image: image::DynamicImage, most: u32) -> image::DynamicImage {
    if image.width().max(image.height()) <= most {
        return image;
    }
    image.thumbnail(most, most)
}

fn handle(image: image::DynamicImage) -> Handle {
    let image = image.into_rgba8();
    Handle::from_rgba(image.width(), image.height(), image.into_raw())
}

/// A whole image, to be seen large.
pub(crate) fn decode(bytes: &[u8]) -> Option<Handle> {
    Some(handle(within(pixels(bytes)?, WHOLE)))
}

fn preview(bytes: &[u8]) -> Option<Handle> {
    Some(handle(within(pixels(bytes)?, PREVIEW)))
}

/// `image` as a JPEG that can be sent. It loses pixels only if it does not fit with all of them.
fn compress(image: &image::DynamicImage) -> Option<Vec<u8>> {
    use image::codecs::jpeg::JpegEncoder;
    // A JPEG is not transparent: what is, is seen on white.
    let image = image.to_rgba8();
    let mut flat = image::RgbImage::from_fn(image.width(), image.height(), |x, y| {
        let [r, g, b, a] = image.get_pixel(x, y).0;
        let on_white = |tone: u8| ((u32::from(tone) * u32::from(a) + 255 * (255 - u32::from(a))) / 255) as u8;
        image::Rgb([on_white(r), on_white(g), on_white(b)])
    });
    for _ in 0..8 {
        let mut bytes = Vec::new();
        let encoder = JpegEncoder::new_with_quality(&mut bytes, 90);
        flat.write_with_encoder(encoder).ok()?;
        if bytes.len() <= images::MAX_SIZE {
            return Some(bytes);
        }
        let less = |side: u32| (side * 3 / 4).max(1);
        flat = image::imageops::thumbnail(&flat, less(flat.width()), less(flat.height()));
    }
    None
}

fn read(source: Source) -> Result<Attached, String> {
    const PASTED: &str = "Pasted image.png";
    let (name, bytes) = match source {
        Source::File(path) => images::read_file(&path).map_err(|error| error.to_string())?,
        Source::Png(bytes) => (PASTED.to_owned(), bytes),
        Source::Tiff(bytes) => (PASTED.to_owned(), pasteboard::png(&bytes).ok_or(INVALID)?),
    };
    let whole = pixels(&bytes).ok_or(INVALID)?;
    let is_large = bytes.len() > images::MAX_SIZE || whole.width().max(whole.height()) > SENT;
    let whole = within(whole, SENT);
    let image = if is_large {
        let bytes = compress(&whole).ok_or_else(|| format!("{name} is too large."))?;
        Image::new("compressed.jpg", bytes)
    } else {
        Image::new(&name, bytes)
    };
    let image = image.map_err(|error| error.to_string())?;
    Ok(Attached {
        id: 0,
        picture: Picture {
            size: Size::new(whole.width() as f32, whole.height() as f32),
            preview: Some(handle(within(whole, PREVIEW))),
            origin: Origin::Sent(image.clone()),
        },
        image,
        since: Instant::now(),
    })
}

/// Reads until there are as many as a message may have, so a huge folder is not read whole.
fn read_all(sources: Vec<Source>) -> Vec<Result<Attached, String>> {
    let mut images = Vec::new();
    let mut good = 0;
    for source in sources {
        if good == MAX_IMAGES {
            images.push(Err(too_many()));
            break;
        }
        let image = read(source);
        good += usize::from(image.is_ok());
        images.push(image);
    }
    images
}

impl Chat {
    /// The images of message `index`.
    pub fn pictures(&self, index: usize) -> &[Picture] {
        let sequence = self.messages.get(index).map(|message| message.sequence);
        let pictures = sequence.and_then(|sequence| self.pictures.get(&sequence));
        pictures.map_or(&[], Vec::as_slice)
    }

    /// Makes room for the images of the messages in `files`, by message id, and loads those not
    /// there yet.
    pub(crate) fn load_pictures(&mut self, mut files: HashMap<String, Vec<PathBuf>>) -> Task<Message> {
        let mut missing = Vec::new();
        for message in &self.messages {
            let Some(files) = files.remove(&message.id) else {
                continue;
            };
            if let Some(there) = self.pictures.get_mut(&message.sequence) {
                // They are stored now: their bytes are not needed.
                for (picture, file) in there.iter_mut().zip(files) {
                    picture.origin = Origin::File(file);
                }
                continue;
            }
            // Their size is known at once, so nothing moves when they come.
            let pictures = files.iter().map(|file| Picture {
                size: measure(file).unwrap_or(Size::new(400.0, 300.0)),
                preview: None,
                origin: Origin::File(file.clone()),
            });
            self.pictures.insert(message.sequence, pictures.collect());
            missing.push((message.sequence, files));
        }
        // What is seen first is at the end.
        missing.reverse();
        let id = self.conversation.id.clone();
        Task::stream(stream::iter(missing).then(move |(sequence, files)| {
            let conversation_id = id.clone();
            async move {
                let load = move || {
                    let load = |file| preview(&std::fs::read(file).ok()?);
                    files.into_iter().map(load).collect()
                };
                Message::Attach(Event::Loaded {
                    conversation_id,
                    sequence,
                    previews: off_thread(load).await.unwrap_or_default(),
                })
            }
        }))
    }
}

impl App {
    /// How many images the message field has.
    pub fn attached(&self) -> usize {
        self.attachments.open.len()
    }

    /// What is said under the thumbnails of the message field.
    pub fn attach_notices(&self) -> Vec<&str> {
        let blocked = (!self.attachments.is_empty() && !self.takes_images()).then_some(UNSUPPORTED);
        let notices = self.attachments.notices.iter().map(String::as_str);
        blocked
            .into_iter()
            .chain(notices.filter(|notice| Some(*notice) != blocked))
            .collect()
    }

    /// Whether the agent of what is open sees images.
    pub fn takes_images(&self) -> bool {
        let core = self.core.as_ref();
        core.is_some_and(|core| core.agents().takes_images(self.agent_id()))
    }

    /// Whether the images of the message field let it be sent.
    pub(crate) fn images_ready(&self) -> bool {
        let place = self.selected().map(str::to_owned);
        !self.attachments.reading.contains_key(&place)
            && (self.attachments.is_empty() || self.takes_images())
    }

    fn can_attach(&self) -> bool {
        self.composer_enabled()
            && self.screen == Screen::Chat
            && !self.has_dialog()
    }

    pub(crate) fn attach_event(&mut self, event: Event) -> Task<Message> {
        match event {
            Event::Paste => {
                self.attachments.clear_notices();
                return self.attach(pasteboard::images());
            }
            Event::Pick => {
                if self.attachments.picking || !self.can_attach() {
                    return Task::none();
                }
                self.attachments.picking = true;
                self.attachments.clear_notices();
                let picker = rfd::AsyncFileDialog::new()
                    .add_filter("Images", &["png", "jpg", "jpeg", "gif", "webp"]);
                return Task::perform(picker.pick_files(), |files| {
                    let files = files.unwrap_or_default();
                    let files = files.iter().map(|file| file.path().to_path_buf()).collect();
                    Message::Attach(Event::Picked(files))
                });
            }
            Event::Picked(files) => {
                self.attachments.picking = false;
                return self.attach(files.into_iter().map(Source::File).collect());
            }
            Event::Dropped(file) => {
                if self.attachments.noticed.is_none_or(|last| last.elapsed() > TOGETHER) {
                    self.attachments.clear_notices();
                }
                if self.can_attach() {
                    self.uncover_chat();
                }
                return self.attach(vec![Source::File(file)]);
            }
            Event::Read { place, images } => self.add(place, images),
            Event::Remove(id) => {
                self.attachments.leave();
                self.attachments.open.retain(|attached| attached.id != id);
                self.attachments.notices.clear();
            }
            Event::Loaded {
                conversation_id,
                sequence,
                previews,
            } => {
                let chat = self.chat_mut(&conversation_id);
                let pictures = chat.and_then(|chat| chat.pictures.get_mut(&sequence));
                for (picture, preview) in pictures.into_iter().flatten().zip(previews) {
                    picture.preview = preview;
                }
            }
        }
        Task::none()
    }

    /// Reads `sources` for the message field of what is open now, whatever is when they are read.
    fn attach(&mut self, sources: Vec<Source>) -> Task<Message> {
        if sources.is_empty() || !self.can_attach() {
            return Task::none();
        }
        if !self.takes_images() {
            self.attachments.notice(UNSUPPORTED.to_owned());
            return Task::none();
        }
        let place = self.selected().map(str::to_owned);
        *self.attachments.reading.entry(place.clone()).or_default() += 1;
        Task::perform(off_thread(move || read_all(sources)), move |images| {
            Message::Attach(Event::Read {
                place: place.clone(),
                images: images.unwrap_or_else(|| vec![Err(INVALID.to_owned())]),
            })
        })
    }

    fn add(&mut self, place: Option<String>, images: Vec<Result<Attached, String>>) {
        let is_open = self.selected() == place.as_deref();
        let all = &mut self.attachments;
        // Without it, its thread was deleted.
        let Some(reading) = all.reading.get_mut(&place) else {
            return;
        };
        *reading -= 1;
        if *reading == 0 {
            all.reading.remove(&place);
        }
        for image in images {
            let there = if is_open {
                &mut all.open
            } else {
                all.kept.entry(place.clone()).or_default()
            };
            let error = match image {
                Ok(_) if there.len() == MAX_IMAGES => too_many(),
                Ok(mut attached) => {
                    all.next += 1;
                    attached.id = all.next;
                    attached.since = Instant::now();
                    there.push(attached);
                    continue;
                }
                Err(error) => error,
            };
            if is_open {
                all.notice(error);
            }
        }
        if all.kept.get(&place).is_some_and(Vec::is_empty) {
            all.kept.remove(&place);
        }
    }

    /// Gives images that could not be sent back to the message field they came from, unless others
    /// are there by now.
    pub(crate) fn give_back_images(&mut self, place: Option<&str>, images: Vec<Attached>) {
        if images.is_empty() {
            return;
        }
        let is_open = self.selected() == place;
        let there = if is_open {
            &mut self.attachments.open
        } else {
            self.attachments.kept.entry(place.map(str::to_owned)).or_default()
        };
        if there.is_empty() {
            *there = images;
        }
    }

    /// The button that chooses images, if the agent sees them.
    pub(crate) fn attach_button(&self) -> Option<Element<'_, Message>> {
        let p = self.palette;
        let pick = Message::Attach(Event::Pick);
        let button = button(icon(Icon::Image, 16.0, p.muted_foreground))
            .padding(4)
            .style(styles::ghost(p))
            .on_press_maybe(self.can_attach().then_some(pick));
        let hint = container(text(ATTACH).size(12))
            .padding([4, 8])
            .style(styles::settings_card(p));
        let button = container(button).id("attach");
        self.takes_images()
            .then(|| tooltip(button, hint, tooltip::Position::Top).gap(8).into())
    }

    /// The thumbnails of the message field and what is said about them. Its place unfolds and folds.
    pub(crate) fn attached_view(&self) -> Element<'_, Message> {
        let p = self.palette;
        let all = &self.attachments;
        let notices = self.attach_notices();
        let is_open = !all.is_empty() || !notices.is_empty();
        let tiles: Vec<_> = if is_open {
            all.open.iter().map(|attached| self.attached_tile(attached)).collect()
        } else {
            let left = all.left.0.iter();
            left.map(|picture| viewer::thumbnail(p, picture.image(), SQUARE, false)).collect()
        };
        let notices: Vec<_> = if is_open {
            notices
        } else {
            all.left.1.iter().map(String::as_str).collect()
        };
        let tiles = (!tiles.is_empty()).then(|| row(tiles).spacing(8).wrap().vertical_spacing(8));
        let notices = notices.into_iter().map(|notice| {
            let notice = text(notice).size(12).color(p.destructive);
            notice.into()
        });
        let content = column![tiles].extend(notices).spacing(8);
        let content = container(content).padding(iced::Padding::ZERO.bottom(8));
        motion::unfold(content, is_open, self.moves())
    }

    fn attached_tile<'a>(&self, attached: &'a Attached) -> Element<'a, Message> {
        let remove = button(container(text("×").size(14)).center(18))
            .padding(0)
            .style(styles::remove_image())
            .on_press(Message::Attach(Event::Remove(attached.id)));
        let remove = container(container(remove).id("remove-image"))
            .padding(3)
            .align_right(SMALL);
        let whole = stack![self.openable(&attached.picture, What::Field(attached.id), SQUARE), remove];
        let whole = container(whole).id("attached");
        motion::pop(whole, self.moves().then_some(attached.since))
    }

    /// The images of message `index`, if it has some.
    pub(crate) fn pictures_view<'a>(&self, chat: &'a Chat, index: usize) -> Option<Element<'a, Message>> {
        let pictures = chat.pictures(index);
        let sequence = chat.messages.get(index)?.sequence;
        let most = if pictures.len() == 1 { ALONE } else { AMONG };
        let tiles = pictures.iter().enumerate().map(|(index, picture)| {
            let what = What::Sent {
                conversation_id: chat.conversation.id.clone(),
                sequence,
                index,
            };
            container(self.openable(picture, what, picture.shown(most))).id("picture").into()
        });
        let tiles = row(tiles).spacing(6).wrap().vertical_spacing(6);
        (!pictures.is_empty()).then(|| tiles.align_x(iced::Right).into())
    }

    /// The thumbnail of `what`: a click opens it.
    fn openable<'a>(&self, picture: &Picture, what: What, size: Size) -> Element<'a, Message> {
        let id = what.id();
        let tile = viewer::thumbnail(self.palette, picture.image(), size, self.is_out(&what));
        let tile = container(tile).id(id);
        if !picture.is_loaded() {
            return tile.into();
        }
        let open = Message::Viewer(viewer::Event::Open(what));
        mouse_area(tile).interaction(mouse::Interaction::Pointer).on_press(open).into()
    }
}

#[cfg(test)]
mod tests {
    use image::{DynamicImage, ImageFormat, Rgba, RgbaImage};

    use super::*;

    #[test]
    fn what_is_too_large_becomes_a_jpeg_with_all_its_pixels_and_what_is_clear_is_white() {
        let mut seed = 7u32;
        let image = RgbaImage::from_fn(1600, 1000, |x, _| {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            let [r, g, b, _] = seed.to_le_bytes();
            Rgba(if x < 100 { [0, 0, 0, 0] } else { [r, g, b, 255] })
        });
        let mut png = std::io::Cursor::new(Vec::new());
        DynamicImage::from(image).write_to(&mut png, ImageFormat::Png).unwrap();
        // Bytes after its end, up to more than what can be sent.
        let mut png = png.into_inner();
        png.resize(png.len().max(images::MAX_SIZE + 1), 0);
        let sent = read(Source::Png(png)).unwrap();
        assert_eq!(sent.image.media_type(), "image/jpeg");
        assert!(sent.image.bytes().len() <= images::MAX_SIZE);
        let seen = pixels(sent.image.bytes()).unwrap().into_rgb8();
        assert_eq!(seen.dimensions(), (1600, 1000));
        assert!(seen.get_pixel(20, 500).0.iter().all(|tone| *tone > 240));
    }

    #[test]
    fn one_that_fits_is_sent_as_it_is() {
        let mut png = std::io::Cursor::new(Vec::new());
        DynamicImage::new_rgb8(30, 20).write_to(&mut png, ImageFormat::Png).unwrap();
        let png = png.into_inner();
        let sent = read(Source::Png(png.clone())).unwrap();
        assert_eq!((sent.image.media_type(), sent.image.bytes()), ("image/png", &png[..]));
        assert_eq!(sent.picture.size, Size::new(30.0, 20.0));
    }
}
