//! The programs that open a folder, as macOS knows them, and their icons.

use std::path::Path;

use iced::widget::image::Handle;
use talo_core::editors::{self, Installed};

/// Looks for the installed ones ([`installed`]; another one in tests).
pub type Finder = fn() -> Vec<Installed>;

/// The side an icon is kept with: two pixels for each point, and some more.
#[cfg(target_os = "macos")]
const PIXELS: usize = 48;

/// The installed ones. It reads the disk: not in the window's thread.
pub fn installed() -> Vec<Installed> {
    editors::installed(place, &editors::folders())
}

#[cfg(target_os = "macos")]
fn place(bundle: &str) -> Option<std::path::PathBuf> {
    use objc2::rc::autoreleasepool;
    use objc2_app_kit::NSWorkspace;
    use objc2_foundation::NSString;

    autoreleasepool(|_| {
        let bundle = NSString::from_str(bundle);
        let url = NSWorkspace::sharedWorkspace().URLForApplicationWithBundleIdentifier(&bundle)?;
        Some(url.path()?.to_string().into())
    })
}

#[cfg(not(target_os = "macos"))]
fn place(_bundle: &str) -> Option<std::path::PathBuf> {
    None
}

/// The icon of the program at `path`. It draws it in a bitmap of its own, which AppKit allows out of the
/// window's thread: the context is of the thread that sets it.
#[cfg(target_os = "macos")]
pub(super) fn icon(path: &Path) -> Option<Handle> {
    use objc2::AllocAnyThread;
    use objc2::rc::autoreleasepool;
    use objc2_app_kit::{
        NSBitmapImageRep, NSDeviceRGBColorSpace, NSGraphicsContext, NSWorkspace,
    };
    use objc2_foundation::{NSPoint, NSRect, NSSize, NSString};

    if !path.exists() {
        return None;
    }
    let mut pixels = autoreleasepool(|_| {
        let picture =
            NSWorkspace::sharedWorkspace().iconForFile(&NSString::from_str(path.to_str()?));
        let side = PIXELS as isize;
        // SAFETY: without planes it keeps the pixels itself, four bytes each, and the color space is
        // AppKit's constant.
        let bitmap = unsafe {
            NSBitmapImageRep::initWithBitmapDataPlanes_pixelsWide_pixelsHigh_bitsPerSample_samplesPerPixel_hasAlpha_isPlanar_colorSpaceName_bytesPerRow_bitsPerPixel(
                NSBitmapImageRep::alloc(),
                std::ptr::null_mut(),
                side,
                side,
                8,
                4,
                true,
                false,
                NSDeviceRGBColorSpace,
                side * 4,
                32,
            )
        }?;
        let context = NSGraphicsContext::graphicsContextWithBitmapImageRep(&bitmap)?;
        NSGraphicsContext::saveGraphicsState_class();
        NSGraphicsContext::setCurrentContext(Some(&context));
        let size = NSSize::new(PIXELS as f64, PIXELS as f64);
        picture.drawInRect(NSRect::new(NSPoint::new(0.0, 0.0), size));
        context.flushGraphics();
        NSGraphicsContext::restoreGraphicsState_class();
        let data = bitmap.bitmapData();
        if data.is_null() {
            return None;
        }
        // SAFETY: it has `side` rows of `side * 4` bytes, and lives until the end of this block.
        Some(unsafe { std::slice::from_raw_parts(data, PIXELS * PIXELS * 4) }.to_vec())
    })?;
    plain(&mut pixels);
    // Nothing was drawn.
    pixels.iter().any(|it| *it > 0).then(|| Handle::from_rgba(PIXELS as u32, PIXELS as u32, pixels))
}

#[cfg(not(target_os = "macos"))]
pub(super) fn icon(_path: &Path) -> Option<Handle> {
    None
}

/// AppKit gives the colors multiplied by their alpha, and iced wants them as they are.
#[cfg(target_os = "macos")]
fn plain(pixels: &mut [u8]) {
    for pixel in pixels.as_chunks_mut::<4>().0 {
        let alpha = u32::from(pixel[3]);
        if alpha == 0 || alpha == 255 {
            continue;
        }
        for color in &mut pixel[..3] {
            *color = (u32::from(*color) * 255 / alpha).min(255) as u8;
        }
    }
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;

    #[test]
    fn s11_a_program_of_the_system_is_found_and_has_its_icon() {
        let found = installed();
        let finder = found.iter().find(|it| it.editor.id == "finder").expect("Finder");
        let Some(Handle::Rgba { width, pixels, .. }) = icon(&finder.path) else {
            panic!("no icon");
        };
        assert_eq!(width as usize, PIXELS);
        let seen = pixels.as_chunks::<4>().0.iter().filter(|pixel| pixel[3] > 200).count();
        assert!(seen > PIXELS * PIXELS / 3, "{seen}");
        assert!(icon(Path::new("/nothing.app")).is_none());
    }

    #[test]
    fn s11_the_colors_of_an_icon_are_as_they_are_without_its_alpha() {
        let mut pixels = [10, 20, 30, 255, 64, 128, 0, 128, 9, 9, 9, 0];
        plain(&mut pixels);
        assert_eq!(pixels, [10, 20, 30, 255, 127, 255, 0, 128, 9, 9, 9, 0]);
    }
}
