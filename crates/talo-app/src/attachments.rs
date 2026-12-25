//! The images of the message field and of the messages (HU #48).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use iced::futures::{StreamExt, stream};
use iced::widget::image::Handle;
use iced::widget::{button, column, container, row, space, stack, text, tooltip};
use iced::{Element, Task};
use talo_core::services::images::{INVALID, Image, MAX_IMAGES, UNSUPPORTED, too_many};

use crate::icons::{Icon, icon};
use crate::{App, Chat, Message, Screen, motion, off_thread, pasteboard, styles};

/// The tooltip of the button that chooses images.
pub const ATTACH: &str = "Attach images";

/// The side of a thumbnail in the message field, and in a message.
const SMALL: f32 = 56.0;
const LARGE: f32 = 96.0;
/// The side it is decoded at, in pixels: `LARGE` on a Retina screen.
const PIXELS: u32 = 192;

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
        thumbnails: Vec<Option<Handle>>,
    },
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
    thumbnail: Handle,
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

    pub fn thumbnails(&self) -> Vec<Option<Handle>> {
        let thumbnails = self.images.iter();
        thumbnails.map(|attached| Some(attached.thumbnail.clone())).collect()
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
    left: (Vec<Handle>, Vec<String>),
    picking: bool,
    next: u64,
}

impl Attachments {
    pub fn is_empty(&self) -> bool {
        self.open.is_empty()
    }

    /// Takes the images of the message field.
    pub fn take(&mut self) -> Vec<Attached> {
        self.leave();
        self.notices.clear();
        std::mem::take(&mut self.open)
    }

    fn leave(&mut self) {
        if !self.open.is_empty() || !self.notices.is_empty() {
            let thumbnails = self.open.iter().map(|attached| attached.thumbnail.clone());
            self.left = (thumbnails.collect(), self.notices.clone());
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

/// The middle square of an image, small.
fn thumbnail(bytes: &[u8]) -> Option<Handle> {
    use image::ImageDecoder;
    let reader = image::ImageReader::new(std::io::Cursor::new(bytes));
    let mut decoder = reader.with_guessed_format().ok()?.into_decoder().ok()?;
    let turned = decoder.orientation().ok()?;
    let whole = image::DynamicImage::from_decoder(decoder).ok()?;
    let side = whole.width().min(whole.height());
    let (x, y) = ((whole.width() - side) / 2, (whole.height() - side) / 2);
    let mut square = whole.crop_imm(x, y, side, side).thumbnail_exact(PIXELS, PIXELS);
    square.apply_orientation(turned);
    Some(Handle::from_rgba(PIXELS, PIXELS, square.into_rgba8().into_raw()))
}

fn read(source: Source) -> Result<Attached, String> {
    const PASTED: &str = "Pasted image.png";
    let image = match source {
        Source::File(path) => Image::read(&path),
        Source::Png(bytes) => Image::new(PASTED, bytes),
        Source::Tiff(bytes) => {
            let png = pasteboard::png(&bytes).ok_or(INVALID)?;
            Image::new(PASTED, png)
        }
    }
    .map_err(|error| error.to_string())?;
    Ok(Attached {
        id: 0,
        thumbnail: thumbnail(image.bytes()).ok_or(INVALID)?,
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
    /// The thumbnails of message `index`; `None` in place of one not loaded.
    pub fn pictures(&self, index: usize) -> &[Option<Handle>] {
        let sequence = self.messages.get(index).map(|message| message.sequence);
        let pictures = sequence.and_then(|sequence| self.pictures.get(&sequence));
        pictures.map_or(&[], Vec::as_slice)
    }

    /// Makes room for the images of the messages in `files`, by message id, and loads those not
    /// there yet.
    pub(crate) fn load_pictures(&mut self, mut files: HashMap<String, Vec<PathBuf>>) -> Task<Message> {
        let mut missing = Vec::new();
        for message in &self.messages {
            if let Some(files) = files.remove(&message.id)
                && !self.pictures.contains_key(&message.sequence)
            {
                self.pictures.insert(message.sequence, vec![None; files.len()]);
                missing.push((message.sequence, files));
            }
        }
        // What is seen first is at the end.
        missing.reverse();
        let id = self.conversation.id.clone();
        Task::stream(stream::iter(missing).then(move |(sequence, files)| {
            let conversation_id = id.clone();
            async move {
                let count = files.len();
                let load = move || {
                    let load = |file| thumbnail(&std::fs::read(file).ok()?);
                    files.into_iter().map(load).collect()
                };
                let thumbnails = off_thread(load).await;
                Message::Attach(Event::Loaded {
                    conversation_id,
                    sequence,
                    thumbnails: thumbnails.unwrap_or_else(|| vec![None; count]),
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
                thumbnails,
            } => {
                if let Some(chat) = self.chat_mut(&conversation_id) {
                    chat.pictures.insert(sequence, thumbnails);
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
            left.map(|thumbnail| tile(p, Some(thumbnail), SMALL)).collect()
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
        let p = self.palette;
        let remove = button(container(text("×").size(14)).center(18))
            .padding(0)
            .style(styles::remove_image())
            .on_press(Message::Attach(Event::Remove(attached.id)));
        let remove = container(container(remove).id("remove-image"))
            .padding(3)
            .align_right(SMALL);
        let whole = stack![tile(p, Some(&attached.thumbnail), SMALL), remove];
        let whole = container(whole).id("attached");
        motion::pop(whole, self.moves().then_some(attached.since))
    }

    /// The thumbnails of message `index`, if it has images.
    pub(crate) fn pictures_view<'a>(&self, chat: &'a Chat, index: usize) -> Option<Element<'a, Message>> {
        let pictures = chat.pictures(index);
        let tiles = pictures.iter().map(|picture| {
            let tile = tile(self.palette, picture.as_ref(), LARGE);
            container(tile).id("picture").into()
        });
        let tiles = row(tiles).spacing(8).wrap().vertical_spacing(8);
        (!pictures.is_empty()).then(|| tiles.into())
    }
}

/// A square with a thumbnail, or its empty place.
fn tile<'a>(
    p: &'static crate::theme::Palette,
    thumbnail: Option<&Handle>,
    side: f32,
) -> Element<'a, Message> {
    let picture: Element<'a, Message> = match thumbnail {
        Some(thumbnail) => iced::widget::image(thumbnail.clone())
            .width(side)
            .height(side)
            .border_radius(8)
            .into(),
        None => space().width(side).height(side).into(),
    };
    container(picture).style(styles::picture(p)).into()
}
