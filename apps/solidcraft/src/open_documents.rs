//! macOS: files opened from Finder (double-click, Open With, a drop on the Dock icon) or with
//! `open -a SolidCraft file` (#997).
//!
//! macOS doesn't pass these on the command line: AppKit hands them to the application delegate's
//! `application:openURLs:`, and when the delegate has no such method it asks `NSDocumentController`,
//! which fails with "SolidCraft cannot open files in the … format" because SolidCraft isn't an
//! `NSDocument` app. winit 0.30's delegate doesn't implement the method, so [`install`] adds it to
//! the delegate's class when the app is about to finish launching: after winit set the delegate and
//! before AppKit delivers the files the app was launched with. The handler queues the paths and
//! brings the window forward, and wakes the UI, which opens them with [`take`] like files named
//! on the command line.
//!
//! The same method receives `solidcraft://` Workshop links (the scheme is registered under
//! `CFBundleURLTypes` in Info.plist): they are queued for the window with the links other
//! launches hand over (`single_instance::hold_links`), which looks each one up and asks first.
//!
//! The delegate also gets `applicationShouldTerminate:`. The Dock's Quit, another app's quit event
//! and the end of the login session go through `NSApplication terminate:`, not through a window's
//! close, and without this method AppKit ends the app with no question about unsaved designs. While
//! the window has something to finish first ([`hold_quits`]) the handler answers "later" and the next
//! frame asks, as for a closed window ([`quit_waiting`]); AppKit, and the app that asked, then wait
//! for [`answer_quit`]. Otherwise the quit goes ahead at once.
//!
//! Adding a method to another crate's Objective-C class has no safe API, hence the `unsafe_code`
//! allowance on [`install`] and [`add_delegate_methods`] (winit overrides `sendEvent:` on
//! `NSApplication` similarly).

use std::ptr::NonNull;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock, PoisonError};

use block2::RcBlock;
use objc2::MainThreadMarker;
use objc2::runtime::{AnyObject, Imp, Sel};
use objc2::sel;
use objc2_app_kit::{NSApplication, NSApplicationTerminateReply, NSApplicationWillFinishLaunchingNotification};
use objc2_foundation::{NSArray, NSNotification, NSNotificationCenter, NSURL};

/// Paths that arrived and haven't been opened yet.
static PENDING: Mutex<Vec<String>> = Mutex::new(Vec::new());
/// The UI to wake when files arrive (unset until the window exists; the first frame opens them).
static UI: OnceLock<egui::Context> = OnceLock::new();

/// Whether a quit has to wait for the window, as of the last frame.
static HOLD: AtomicBool = AtomicBool::new(false);
/// macOS asked the app to quit and was held back; the window has not taken it up yet.
static QUIT: AtomicBool = AtomicBool::new(false);
/// AppKit waits to hear whether the app quits ([`answer_quit`]).
static UNANSWERED: AtomicBool = AtomicBool::new(false);

/// Handle open-document and quit events from now on. Call before the event loop runs.
#[allow(unsafe_code)]
pub fn install() {
    let block = RcBlock::new(|_: NonNull<NSNotification>| add_delegate_methods());
    // SAFETY: the name is AppKit's notification constant; no object or queue filter, so the block
    // runs on the posting thread (AppKit posts it on the main thread). The block captures nothing,
    // so it is sendable. The notification center keeps the registration (and the block) for the
    // life of the app.
    unsafe {
        NSNotificationCenter::defaultCenter().addObserverForName_object_queue_usingBlock(
            Some(NSApplicationWillFinishLaunchingNotification),
            None,
            None,
            &block,
        );
    }
}

/// Bring `ctx`'s window forward when files arrive, including files queued during startup.
pub fn set_ui(ctx: &egui::Context) {
    // Set once; a second call would hand over the same context.
    if UI.set(ctx.clone()).is_ok() && !PENDING.lock().unwrap_or_else(PoisonError::into_inner).is_empty() {
        bring_forward(ctx);
    }
}

fn bring_forward(ctx: &egui::Context) {
    // Focus alone is ignored when AppKit still marks a window on another Space as key.
    // Showing it also orders it to the front; restore it first so focus can activate the app.
    for command in [egui::ViewportCommand::Minimized(false), egui::ViewportCommand::Visible(true), egui::ViewportCommand::Focus] {
        ctx.send_viewport_cmd_to(egui::ViewportId::ROOT, command);
    }
}

/// The paths that arrived since the last call.
pub fn take() -> Vec<String> {
    std::mem::take(&mut *PENDING.lock().unwrap_or_else(PoisonError::into_inner))
}

/// Say whether a quit that comes before the next frame has to wait for the window.
pub fn hold_quits(hold: bool) {
    HOLD.store(hold, Ordering::SeqCst);
}

/// Whether macOS asked the app to quit and the window has not taken it up ([`quit_taken_up`]).
pub fn quit_waiting() -> bool {
    QUIT.load(Ordering::SeqCst)
}

/// The window asks about the unsaved designs now, or is closing: Cancel must not ask again.
pub fn quit_taken_up() {
    QUIT.store(false, Ordering::SeqCst);
}

/// Tell AppKit, if it waits, whether the app quits, once that is known ([`reply_due`]). Returns
/// whether AppKit now ends the app, so the window need not close.
pub fn answer_quit(ready: bool, under_way: bool) -> bool {
    let Some(mtm) = MainThreadMarker::new() else { return false };
    let Some(quit) = reply_due(ready, under_way) else { return false };
    NSApplication::sharedApplication(mtm).replyToApplicationShouldTerminate(quit);
    quit
}

/// The one reply AppKit waits for: yes once the app is `ready` to close, no once the window took
/// the quit up and it is no longer `under_way` (Cancel, or a save that failed).
fn reply_due(ready: bool, under_way: bool) -> Option<bool> {
    let reply = if ready {
        true
    } else if !quit_waiting() && !under_way {
        false
    } else {
        return None;
    };
    UNANSWERED.swap(false, Ordering::SeqCst).then_some(reply)
}

/// `application:openURLs:` and `applicationShouldTerminate:` on the application delegate's class.
#[allow(unsafe_code)]
fn add_delegate_methods() {
    let Some(mtm) = MainThreadMarker::new() else { return };
    let Some(delegate) = NSApplication::sharedApplication(mtm).delegate() else {
        log::warn!("no application delegate; files opened from Finder won't open, and a quit from the Dock won't ask about unsaved designs");
        return;
    };
    let class = AsRef::<AnyObject>::as_ref(&*delegate).class();
    let handler: extern "C-unwind" fn(&AnyObject, Sel, &AnyObject, &NSArray<NSURL>) = open_urls;
    // SAFETY: `Imp` is the untyped form of a method implementation; the Objective-C runtime calls
    // it with the arguments the type encoding declares, which match `open_urls`: no return value
    // (`v`), the receiver (`@`), the selector (`:`), the application (`@`) and the URL array (`@`).
    let added = unsafe {
        let imp = std::mem::transmute::<extern "C-unwind" fn(&AnyObject, Sel, &AnyObject, &NSArray<NSURL>), Imp>(handler);
        objc2::ffi::class_addMethod(std::ptr::from_ref(class).cast_mut(), sel!(application:openURLs:), imp, c"v@:@@".as_ptr())
    };
    if !added.as_bool() {
        log::warn!("the application delegate already handles open-document events");
    }
    let handler: extern "C-unwind" fn(&AnyObject, Sel, &AnyObject) -> NSApplicationTerminateReply = should_terminate;
    // SAFETY: as above; `should_terminate` returns AppKit's reply, an `NSUInteger` (`Q` on every
    // 64-bit Mac), and takes the receiver (`@`), the selector (`:`) and the application (`@`).
    let added = unsafe {
        let imp = std::mem::transmute::<extern "C-unwind" fn(&AnyObject, Sel, &AnyObject) -> NSApplicationTerminateReply, Imp>(handler);
        objc2::ffi::class_addMethod(std::ptr::from_ref(class).cast_mut(), sel!(applicationShouldTerminate:), imp, c"Q@:@".as_ptr())
    };
    if !added.as_bool() {
        log::warn!("the application delegate already answers quit events");
    }
}

/// AppKit asks this before it ends the app. While quits are held the answer is "later": the window
/// asks about unsaved designs first, then says whether the app quits ([`answer_quit`]). A panic
/// stops here and quits, as without this method.
extern "C-unwind" fn should_terminate(_delegate: &AnyObject, _cmd: Sel, _app: &AnyObject) -> NSApplicationTerminateReply {
    let held = std::panic::catch_unwind(|| {
        let Some(ctx) = UI.get().filter(|_| HOLD.load(Ordering::SeqCst)) else { return false };
        QUIT.store(true, Ordering::SeqCst);
        UNANSWERED.store(true, Ordering::SeqCst);
        log::info!("quit asked by macOS: held back until the window has finished");
        bring_forward(ctx);
        true
    });
    if held.unwrap_or(false) { NSApplicationTerminateReply::TerminateLater } else { NSApplicationTerminateReply::TerminateNow }
}

/// AppKit calls this; a panic stops here instead of unwinding through AppKit's frames.
extern "C-unwind" fn open_urls(_delegate: &AnyObject, _cmd: Sel, _app: &AnyObject, urls: &NSArray<NSURL>) {
    if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| queue(urls))).is_err() {
        log::warn!("files opened from Finder were dropped after an internal error");
    }
}

/// Queue the files and Workshop links among `urls` and bring the window forward.
fn queue(urls: &NSArray<NSURL>) {
    // Only file URLs: macOS 27 turns an https URL's path into a file path too.
    let paths: Vec<_> = urls.iter().filter(|u| u.isFileURL()).filter_map(|u| u.to_file_path()).map(|p| p.to_string_lossy().into_owned()).collect();
    let links: Vec<String> = urls
        .iter()
        .filter(|u| !u.isFileURL())
        .filter_map(|u| u.absoluteString())
        .map(|s| s.to_string())
        .filter(|s| solidcraft_ui_egui::workshop::link::looks_like_link(s))
        .collect();
    if paths.is_empty() && links.is_empty() {
        return;
    }
    PENDING.lock().unwrap_or_else(PoisonError::into_inner).extend(paths);
    crate::single_instance::hold_links(links);
    if let Some(ctx) = UI.get() {
        bring_forward(ctx);
    }
}

#[cfg(test)]
mod tests {
    use objc2::runtime::NSObject;
    use objc2_foundation::NSString;

    use super::*;

    fn window_commands(ctx: &egui::Context, mut action: impl FnMut()) -> Vec<egui::ViewportCommand> {
        let mut output = ctx.run_ui(Default::default(), |_| action());
        // This test has no renderer to consume font textures.
        output.textures_delta.clear();
        output
            .viewport_output
            .remove(&egui::ViewportId::ROOT)
            .unwrap()
            .commands
            .into_iter()
            .filter(|command| !matches!(command, egui::ViewportCommand::SetTheme(_)))
            .collect()
    }

    /// Finder files wait for the UI and bring its window forward once per file event. A quit from
    /// macOS is held back only while quits are held, and then waits until the window takes it up.
    /// One test: both use the one UI the process has.
    #[test]
    fn opened_files_and_quits_wait_for_the_ui() {
        let web = NSURL::URLWithString(&NSString::from_str("https://example.com/a.solidcraft")).unwrap();
        let urls = NSArray::from_retained_slice(&[
            NSURL::from_file_path("/tmp/a b.solidcraft").unwrap(),
            web.clone(),
            NSURL::from_file_path("/tmp/c.step").unwrap(),
        ]);
        let any = NSObject::new();
        open_urls(&any, sel!(application:openURLs:), &any, &urls);

        let ctx = egui::Context::default();
        let bring_forward = [egui::ViewportCommand::Minimized(false), egui::ViewportCommand::Visible(true), egui::ViewportCommand::Focus];
        assert_eq!(window_commands(&ctx, || set_ui(&ctx)), bring_forward, "startup files must bring the window forward");

        // Invalid or empty events must not refocus the window, even with files still pending.
        let web_only = NSArray::from_retained_slice(&[web]);
        let empty = NSArray::from_retained_slice(&[]);
        assert!(
            window_commands(&ctx, || {
                open_urls(&any, sel!(application:openURLs:), &any, &web_only);
                open_urls(&any, sel!(application:openURLs:), &any, &empty);
                set_ui(&ctx);
            })
            .is_empty()
        );
        assert!(
            window_commands(&ctx, || {
                assert_eq!(take(), ["/tmp/a b.solidcraft", "/tmp/c.step"]);
                assert!(take().is_empty());
            })
            .is_empty()
        );

        assert_eq!(window_commands(&ctx, || open_urls(&any, sel!(application:openURLs:), &any, &urls)), bring_forward);
        assert_eq!(take(), ["/tmp/a b.solidcraft", "/tmp/c.step"]);
        assert!(window_commands(&ctx, || set_ui(&ctx)).is_empty(), "idle frames must leave focus alone");
        assert!(take().is_empty());

        let quit = || should_terminate(&any, sel!(applicationShouldTerminate:), &any);
        assert!(window_commands(&ctx, || assert_eq!(quit(), NSApplicationTerminateReply::TerminateNow)).is_empty());
        assert!(!quit_waiting(), "nothing unsaved: macOS quits the app itself");
        hold_quits(true);
        assert_eq!(window_commands(&ctx, || assert_eq!(quit(), NSApplicationTerminateReply::TerminateLater)), bring_forward);
        assert!(quit_waiting() && reply_due(false, false).is_none(), "the quit waits while a file picker is open");
        quit_taken_up();
        assert!(!quit_waiting(), "the window asks once for each quit");
        assert_eq!(reply_due(false, true), None, "no reply while the question is open");
        assert_eq!(reply_due(false, false), Some(false), "Cancel: the app stays");
        assert_eq!(reply_due(false, false), None, "one reply for each quit");
        assert_eq!(quit(), NSApplicationTerminateReply::TerminateLater);
        quit_taken_up();
        assert_eq!(reply_due(false, true), None, "Don't Save: the remembered views are still being written");
        assert_eq!(reply_due(true, true), Some(true), "Don't Save: the app quits");
        assert_eq!(reply_due(true, true), None);
        hold_quits(false);
        assert_eq!(quit(), NSApplicationTerminateReply::TerminateNow);
    }
}
