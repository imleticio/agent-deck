//! What the macOS clipboard has besides text (HU #48): iced only reads that.

use std::path::PathBuf;

use crate::attachments::Source;

/// The images that pasting would attach; empty if it has text, or nothing to attach.
#[cfg(target_os = "macos")]
pub(crate) fn images() -> Vec<Source> {
    read(&objc2_app_kit::NSPasteboard::generalPasteboard())
}

#[cfg(not(target_os = "macos"))]
pub(crate) fn images() -> Vec<Source> {
    Vec::new()
}

/// Files copied in Finder come with their names as text, so they are looked for first. Other text
/// wins over an image: some apps copy both.
#[cfg(target_os = "macos")]
#[allow(deprecated)] // The new types say a file by a reference, and not by its path.
fn read(pasteboard: &objc2_app_kit::NSPasteboard) -> Vec<Source> {
    use objc2_app_kit::{
        NSFilenamesPboardType, NSPasteboardTypePNG, NSPasteboardTypeString, NSPasteboardTypeTIFF,
    };
    use objc2_foundation::{NSArray, NSString};

    // SAFETY: constants of AppKit.
    let (files, text, png, tiff) = unsafe {
        (
            NSFilenamesPboardType,
            NSPasteboardTypeString,
            NSPasteboardTypePNG,
            NSPasteboardTypeTIFF,
        )
    };
    let files = pasteboard
        .propertyListForType(files)
        .and_then(|list| list.downcast::<NSArray>().ok());
    let files: Vec<PathBuf> = files
        .iter()
        .flat_map(|list| list.iter())
        .filter_map(|file| file.downcast::<NSString>().ok())
        .map(|file| file.to_string().into())
        .collect();
    if files.iter().any(|file| crate::attachments::is_image(file)) {
        return files.into_iter().map(Source::File).collect();
    }
    if !files.is_empty() || pasteboard.stringForType(text).is_some() {
        return Vec::new();
    }
    let data = |kind| pasteboard.dataForType(kind).map(|data| data.to_vec());
    let image = data(png).map(Source::Png);
    let image = image.or_else(|| data(tiff).map(Source::Tiff));
    image.into_iter().collect()
}

/// The PNG of a TIFF, which is how many apps copy an image.
#[cfg(target_os = "macos")]
pub(crate) fn png(tiff: &[u8]) -> Option<Vec<u8>> {
    use objc2_app_kit::{NSBitmapImageFileType, NSBitmapImageRep};
    use objc2_foundation::{NSData, NSDictionary};

    let image = NSBitmapImageRep::imageRepWithData(&NSData::with_bytes(tiff))?;
    // SAFETY: no properties, so none has a wrong type.
    let png = unsafe {
        image.representationUsingType_properties(NSBitmapImageFileType::PNG, &NSDictionary::new())
    };
    Some(png?.to_vec())
}

#[cfg(not(target_os = "macos"))]
pub(crate) fn png(_tiff: &[u8]) -> Option<Vec<u8>> {
    None
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use objc2_app_kit::{
        NSPasteboard, NSPasteboardTypePNG, NSPasteboardTypeString, NSPasteboardTypeTIFF,
    };
    use objc2_foundation::{NSData, NSString};

    use super::{png, read};
    use crate::attachments::Source;

    /// One of the test's own: that of the user is not touched.
    fn pasteboard() -> objc2::rc::Retained<NSPasteboard> {
        let pasteboard = NSPasteboard::pasteboardWithUniqueName();
        pasteboard.clearContents();
        pasteboard
    }

    #[test]
    fn ca5_an_image_is_attached_and_text_is_still_text() {
        // SAFETY: constants of AppKit.
        let (text, image) = unsafe { (NSPasteboardTypeString, NSPasteboardTypePNG) };
        let copied = pasteboard();
        assert!(read(&copied).is_empty());
        copied.setData_forType(Some(&NSData::with_bytes(b"png")), image);
        assert!(matches!(&read(&copied)[..], [Source::Png(bytes)] if bytes == b"png"));
        copied.setString_forType(&NSString::from_str("words"), text);
        assert!(read(&copied).is_empty());
    }

    #[test]
    fn ca5_a_tiff_becomes_a_png() {
        // A white pixel: little-endian, 1x1, 8 bits, its strip at 8.
        let mut tiff = b"II*\0\x0c\0\0\0\xff\0\0\0".to_vec();
        let entries: [(u16, u16, u32); 8] = [
            (256, 3, 1), (257, 3, 1), (258, 3, 8), (259, 3, 1),
            (262, 3, 1), (273, 4, 8), (278, 3, 1), (279, 4, 1),
        ];
        tiff.extend((entries.len() as u16).to_le_bytes());
        for (tag, kind, value) in entries {
            tiff.extend(tag.to_le_bytes());
            tiff.extend(kind.to_le_bytes());
            tiff.extend(1u32.to_le_bytes());
            tiff.extend(value.to_le_bytes());
        }
        tiff.extend([0; 4]);
        // SAFETY: a constant of AppKit.
        let kind = unsafe { NSPasteboardTypeTIFF };
        let copied = pasteboard();
        copied.setData_forType(Some(&NSData::with_bytes(&tiff)), kind);
        let found = read(&copied);
        let [Source::Tiff(bytes)] = &found[..] else {
            panic!("{found:?}");
        };
        assert!(png(bytes).unwrap().starts_with(b"\x89PNG\r\n\x1a\n"));
        assert!(png(b"no").is_none());
    }
}
