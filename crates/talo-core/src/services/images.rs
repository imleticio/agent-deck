//! The images of the messages (HU #48), in `<data_dir>/attachments/<thread>/<message>/`. They may
//! be private: they stay on this computer and go with their thread.

use std::collections::HashMap;
use std::fmt;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use uuid::Uuid;

use crate::errors::{AppError, AppResult};

/// How many images a message may have.
pub const MAX_IMAGES: usize = 10;
/// How many bytes an image may have to be sent.
pub const MAX_SIZE: usize = 5 * 1024 * 1024;
/// How many a file may have to be read.
pub const MAX_FILE: usize = 50 * 1024 * 1024;
pub const UNSUPPORTED: &str = "This model does not support images.";
pub const INVALID: &str = "Only PNG, JPEG, GIF and WebP images can be attached.";

const FOLDER: &str = "attachments";

pub fn too_many() -> String {
    format!("You can attach up to {MAX_IMAGES} images.")
}

/// An image to send, already checked.
#[derive(Clone, PartialEq, Eq)]
pub struct Image {
    extension: &'static str,
    bytes: Arc<[u8]>,
}

impl fmt::Debug for Image {
    /// Without its bytes, which are many and may be private.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Image({}, {} bytes)", self.extension, self.bytes.len())
    }
}

impl Image {
    /// Checks `bytes` against the extension of `name`.
    pub fn new(name: &str, bytes: Vec<u8>) -> AppResult<Self> {
        let extension = extension(name)?;
        if bytes.len() > MAX_SIZE {
            return Err(too_large(name));
        }
        if !valid_image(extension, &bytes) {
            return Err(invalid());
        }
        Ok(Self {
            extension,
            bytes: bytes.into(),
        })
    }

    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    pub fn media_type(&self) -> &'static str {
        match self.extension {
            "png" => "image/png",
            "gif" => "image/gif",
            "webp" => "image/webp",
            _ => "image/jpeg",
        }
    }
}

/// The name and the bytes of the image in `path`, which may have to be made smaller to be sent.
pub fn read_file(path: &Path) -> AppResult<(String, Vec<u8>)> {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let extension = extension(&name)?;
    let unread = || AppError::new("validation", format!("Could not read {name}."));
    // Opening a pipe would wait for ever.
    if !path.is_file() {
        return Err(unread());
    }
    let mut bytes = Vec::new();
    fs::File::open(path)
        .and_then(|file| file.take(MAX_FILE as u64 + 1).read_to_end(&mut bytes))
        .map_err(|_| unread())?;
    if bytes.len() > MAX_FILE {
        return Err(AppError::new("validation", format!("{name} is larger than 50 MB.")));
    }
    if !valid_image(extension, &bytes) {
        return Err(invalid());
    }
    Ok((name.into_owned(), bytes))
}

fn invalid() -> AppError {
    AppError::new("validation", INVALID)
}

fn too_large(name: &str) -> AppError {
    AppError::new("validation", format!("{name} is larger than 5 MB."))
}

fn extension(name: &str) -> AppResult<&'static str> {
    let found = Path::new(name).extension().and_then(|found| found.to_str());
    let found = found.unwrap_or_default().to_ascii_lowercase();
    ["png", "jpg", "jpeg", "gif", "webp"]
        .into_iter()
        .find(|known| *known == found)
        .ok_or_else(invalid)
}

/// Whether `bytes` start as a file with `extension` does.
pub(crate) fn valid_image(extension: &str, bytes: &[u8]) -> bool {
    match extension {
        "png" => bytes.starts_with(b"\x89PNG\r\n\x1a\n"),
        "jpg" | "jpeg" => bytes.starts_with(b"\xff\xd8\xff"),
        "gif" => bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a"),
        "webp" => bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP"),
        _ => false,
    }
}

fn storage_error(error: std::io::Error) -> AppError {
    AppError::new("storage", format!("Could not save the images: {error}"))
}

/// Images written before their message is there, removed unless they are [`given`](Self::give).
pub(crate) struct Staged {
    folder: PathBuf,
    given: bool,
}

/// Writes `images` in the folder of `conversation`; `None` without any.
pub(crate) fn stage(
    data_dir: &Path,
    conversation: &str,
    images: &[Image],
) -> AppResult<Option<Staged>> {
    if images.is_empty() {
        return Ok(None);
    }
    let folder = data_dir
        .join(FOLDER)
        .join(conversation)
        .join(format!(".{}", Uuid::new_v4()));
    fs::create_dir_all(&folder).map_err(storage_error)?;
    let staged = Staged {
        folder,
        given: false,
    };
    for (index, image) in images.iter().enumerate() {
        let file = staged.folder.join(format!("{index:02}.{}", image.extension));
        fs::write(file, &image.bytes).map_err(storage_error)?;
    }
    Ok(Some(staged))
}

impl Staged {
    /// They are those of `message` from now on.
    pub(crate) fn give(mut self, message: &str) -> AppResult<()> {
        fs::rename(&self.folder, self.folder.with_file_name(message)).map_err(storage_error)?;
        self.given = true;
        Ok(())
    }
}

impl Drop for Staged {
    fn drop(&mut self) {
        if !self.given {
            let _ = fs::remove_dir_all(&self.folder);
        }
    }
}

/// The files of the images of each message of `conversation`, in the order they were sent.
pub(crate) fn of(data_dir: &Path, conversation: &str) -> HashMap<String, Vec<PathBuf>> {
    let list = |folder: &Path| -> Vec<PathBuf> {
        let entries = fs::read_dir(folder).into_iter().flatten().flatten();
        entries.map(|entry| entry.path()).collect()
    };
    let messages = list(&data_dir.join(FOLDER).join(conversation));
    let messages = messages.into_iter().filter_map(|folder| {
        let message = folder.file_name()?.to_str()?.to_owned();
        let mut images = list(&folder);
        images.sort();
        (!message.starts_with('.') && !images.is_empty()).then_some((message, images))
    });
    messages.collect()
}

/// Removes the images of `conversation`, a thread that was deleted.
pub(crate) fn delete(data_dir: &Path, conversation: &str) {
    let _ = fs::remove_dir_all(data_dir.join(FOLDER).join(conversation));
}
