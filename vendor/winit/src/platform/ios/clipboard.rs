//! Explicit user-initiated access to UIKit's system pasteboard.
//! This boundary never polls the pasteboard and never bypasses iOS paste permission.

use objc2::rc::Retained;
use objc2_foundation::{MainThreadMarker, NSData, NSString};
use objc2_ui_kit::{UIImage, UIImagePNGRepresentation, UIPasteboard};

const MAX_BYTES: usize = 64 * 1024 * 1024;
const MAX_PIXELS: f64 = 16_777_216.0;

/// Check whether UIKit's system pasteboard currently holds any string without reading its
/// contents (avoids triggering the iOS 16+ paste permission prompt merely to enable a menu item).
pub fn has_text() -> bool {
    let Some(_main) = MainThreadMarker::new() else {
        return false;
    };
    // SAFETY: UIKit pasteboard access is confined to the main thread.
    unsafe { UIPasteboard::generalPasteboard().hasStrings() }
}

/// Read text for an explicit Paste action. UIKit may ask the user for permission.
pub fn text() -> Option<String> {
    let _main = MainThreadMarker::new()?;
    // SAFETY: UIKit pasteboard access is confined to the main thread.
    let pasteboard = unsafe { UIPasteboard::generalPasteboard() };
    if !unsafe { pasteboard.hasStrings() } {
        return None;
    }
    let text = unsafe { pasteboard.string() }?;
    let text = text.to_string();
    (text.len() <= MAX_BYTES).then_some(text)
}

/// Copy text to the system pasteboard.
pub fn set_text(text: &str) -> Result<(), &'static str> {
    let _main = MainThreadMarker::new().ok_or("clipboard requires the UIKit main thread")?;
    if text.len() > MAX_BYTES {
        return Err("clipboard text is too large");
    }
    // SAFETY: Main thread, and UIKit copies the supplied string.
    unsafe { UIPasteboard::generalPasteboard().setString(Some(&NSString::from_str(text))) };
    Ok(())
}

fn bounded_image(image: &UIImage) -> bool {
    // SAFETY: The caller has established the main-thread invariant.
    let size = unsafe { image.size() };
    let scale = unsafe { image.scale() };
    let width = size.width * scale;
    let height = size.height * scale;
    width.is_finite()
        && height.is_finite()
        && width > 0.0
        && height > 0.0
        && width <= 16_384.0
        && height <= 16_384.0
        && width * height <= MAX_PIXELS
}

/// Read a system image as PNG, with a bound before image serialization/allocation.
pub fn image_png() -> Option<Vec<u8>> {
    let _main = MainThreadMarker::new()?;
    // SAFETY: UIKit pasteboard access is confined to the main thread.
    let pasteboard = unsafe { UIPasteboard::generalPasteboard() };
    if !unsafe { pasteboard.hasImages() } {
        return None;
    }
    let image = unsafe { pasteboard.image() }?;
    if !bounded_image(&image) {
        return None;
    }
    // SAFETY: UIImagePNGRepresentation returns an autoreleased NSData or nil.
    let data = unsafe { Retained::retain(UIImagePNGRepresentation(&image)) }?;
    (data.bytes().len() <= MAX_BYTES).then(|| data.bytes().to_vec())
}

/// Copy a bounded PNG to the system pasteboard as UIImage (usable by other apps).
pub fn set_image_png(png: Vec<u8>) -> Result<(), &'static str> {
    let _main = MainThreadMarker::new().ok_or("clipboard requires the UIKit main thread")?;
    if png.len() > MAX_BYTES {
        return Err("clipboard image is too large");
    }
    let data = NSData::from_vec(png);
    // SAFETY: Main thread; UIKit validates the encoded image data and returns nil on failure.
    let image = unsafe { UIImage::imageWithData(&data) }.ok_or("invalid clipboard image")?;
    if !bounded_image(&image) {
        return Err("clipboard image dimensions exceed the limit");
    }
    // SAFETY: Main thread; the pasteboard retains its image.
    unsafe { UIPasteboard::generalPasteboard().setImage(Some(&image)) };
    Ok(())
}
