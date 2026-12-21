//! # iOS / UIKit
//!
//! Winit has an OS requirement of iOS 8 or higher, and is regularly tested on
//! iOS 9.3.
//!
//! ## Window initialization
//!
//! iOS's main `UIApplicationMain` does some init work that's required by all
//! UI-related code (see issue [#1705]). It is best to create your windows
//! inside [`ApplicationHandler::resumed`].
//!
//! [#1705]: https://github.com/rust-windowing/winit/issues/1705
//! [`ApplicationHandler::resumed`]: crate::application::ApplicationHandler::resumed
//!
//! ## Building app
//!
//! To build ios app you will need rustc built for this targets:
//!
//!  - armv7-apple-ios
//!  - armv7s-apple-ios
//!  - i386-apple-ios
//!  - aarch64-apple-ios
//!  - x86_64-apple-ios
//!
//! Then
//!
//! ```
//! cargo build --target=...
//! ```
//! The simplest way to integrate your app into xcode environment is to build it
//! as a static library. Wrap your main function and export it.
//!
//! ```rust, ignore
//! #[no_mangle]
//! pub extern fn start_winit_app() {
//!     start_inner()
//! }
//!
//! fn start_inner() {
//!    ...
//! }
//! ```
//!
//! Compile project and then drag resulting .a into Xcode project. Add winit.h to xcode.
//!
//! ```ignore
//! void start_winit_app();
//! ```
//!
//! Use start_winit_app inside your xcode's main function.
//!
//!
//! ## App lifecycle and events
//!
//! iOS environment is very different from other platforms and you must be very
//! careful with it's events. Familiarize yourself with
//! [app lifecycle](https://developer.apple.com/library/ios/documentation/UIKit/Reference/UIApplicationDelegate_Protocol/).
//!
//! This is how those event are represented in winit:
//!
//!  - applicationDidBecomeActive is Resumed
//!  - applicationWillResignActive is Suspended
//!  - applicationWillTerminate is LoopExiting
//!
//! Keep in mind that after LoopExiting event is received every attempt to draw with
//! opengl will result in segfault.
//!
//! Also note that app may not receive the LoopExiting event if suspended; it might be SIGKILL'ed.
//!
//! ## Custom `UIApplicationDelegate`
//!
//! Winit usually handles everything related to the lifecycle events of the application. Sometimes,
//! though, you might want to access some of the more niche stuff that [the application
//! delegate][app-delegate] provides. This functionality is not exposed directly in Winit, since it
//! would increase the API surface by quite a lot. Instead, Winit guarantees that it will not
//! register an application delegate by default, so you can set up a custom one in a nib file instead.
//! [`enable_scene_windows`] explicitly opts into winit's scene-discard delegate.
//!
//! [app-delegate]: https://developer.apple.com/documentation/uikit/uiapplicationdelegate?language=objc

/// Native clipboard integration.
pub mod clipboard;
/// Native document pickers and sharing.
pub mod documents;

use std::os::raw::c_void;

use crate::event_loop::EventLoop;
use crate::monitor::{MonitorHandle, VideoModeHandle};
use crate::window::{Window, WindowAttributes};

/// Additional methods on [`EventLoop`] that are specific to iOS.
pub trait EventLoopExtIOS {
    /// Returns the [`Idiom`] (phone/tablet/tv/etc) for the current device.
    fn idiom(&self) -> Idiom;
}

impl<T: 'static> EventLoopExtIOS for EventLoop<T> {
    fn idiom(&self) -> Idiom {
        self.event_loop.idiom()
    }
}

/// Additional methods on [`Window`] that are specific to iOS.
pub trait WindowExtIOS {
    /// Sets the [`contentScaleFactor`] of the underlying [`UIWindow`] to `scale_factor`.
    ///
    /// The default value is device dependent, and it's recommended GLES or Metal applications set
    /// this to [`MonitorHandle::scale_factor()`].
    ///
    /// [`UIWindow`]: https://developer.apple.com/documentation/uikit/uiwindow?language=objc
    /// [`contentScaleFactor`]: https://developer.apple.com/documentation/uikit/uiview/1622657-contentscalefactor?language=objc
    fn set_scale_factor(&self, scale_factor: f64);

    /// Sets the valid orientations for the [`Window`].
    ///
    /// The default value is [`ValidOrientations::LandscapeAndPortrait`].
    ///
    /// This changes the value returned by
    /// [`-[UIViewController supportedInterfaceOrientations]`](https://developer.apple.com/documentation/uikit/uiviewcontroller/1621435-supportedinterfaceorientations?language=objc),
    /// and then calls
    /// [`-[UIViewController attemptRotationToDeviceOrientation]`](https://developer.apple.com/documentation/uikit/uiviewcontroller/1621400-attemptrotationtodeviceorientati?language=objc).
    fn set_valid_orientations(&self, valid_orientations: ValidOrientations);

    /// Sets whether the [`Window`] prefers the home indicator hidden.
    ///
    /// The default is to prefer showing the home indicator.
    ///
    /// This changes the value returned by
    /// [`-[UIViewController prefersHomeIndicatorAutoHidden]`](https://developer.apple.com/documentation/uikit/uiviewcontroller/2887510-prefershomeindicatorautohidden?language=objc),
    /// and then calls
    /// [`-[UIViewController setNeedsUpdateOfHomeIndicatorAutoHidden]`](https://developer.apple.com/documentation/uikit/uiviewcontroller/2887509-setneedsupdateofhomeindicatoraut?language=objc).
    ///
    /// This only has an effect on iOS 11.0+.
    fn set_prefers_home_indicator_hidden(&self, hidden: bool);

    /// Sets the screen edges for which the system gestures will take a lower priority than the
    /// application's touch handling.
    ///
    /// This changes the value returned by
    /// [`-[UIViewController preferredScreenEdgesDeferringSystemGestures]`](https://developer.apple.com/documentation/uikit/uiviewcontroller/2887512-preferredscreenedgesdeferringsys?language=objc),
    /// and then calls
    /// [`-[UIViewController setNeedsUpdateOfScreenEdgesDeferringSystemGestures]`](https://developer.apple.com/documentation/uikit/uiviewcontroller/2887507-setneedsupdateofscreenedgesdefer?language=objc).
    ///
    /// This only has an effect on iOS 11.0+.
    fn set_preferred_screen_edges_deferring_system_gestures(&self, edges: ScreenEdge);

    /// Sets whether the [`Window`] prefers the status bar hidden.
    ///
    /// The default is to prefer showing the status bar.
    ///
    /// This sets the value of the
    /// [`prefersStatusBarHidden`](https://developer.apple.com/documentation/uikit/uiviewcontroller/1621440-prefersstatusbarhidden?language=objc)
    /// property.
    ///
    /// [`setNeedsStatusBarAppearanceUpdate()`](https://developer.apple.com/documentation/uikit/uiviewcontroller/1621354-setneedsstatusbarappearanceupdat?language=objc)
    /// is also called for you.
    fn set_prefers_status_bar_hidden(&self, hidden: bool);

    /// Sets the preferred status bar style for the [`Window`].
    ///
    /// The default is system-defined.
    ///
    /// This sets the value of the
    /// [`preferredStatusBarStyle`](https://developer.apple.com/documentation/uikit/uiviewcontroller/1621416-preferredstatusbarstyle?language=objc)
    /// property.
    ///
    /// [`setNeedsStatusBarAppearanceUpdate()`](https://developer.apple.com/documentation/uikit/uiviewcontroller/1621354-setneedsstatusbarappearanceupdat?language=objc)
    /// is also called for you.
    fn set_preferred_status_bar_style(&self, status_bar_style: StatusBarStyle);

    /// Sets whether the [`Window`] should recognize pinch gestures.
    ///
    /// The default is to not recognize gestures.
    fn recognize_pinch_gesture(&self, should_recognize: bool);

    /// Sets whether the [`Window`] should recognize pan gestures.
    ///
    /// The default is to not recognize gestures.
    /// Installs [`UIPanGestureRecognizer`](https://developer.apple.com/documentation/uikit/uipangesturerecognizer) onto view
    ///
    /// Set the minimum number of touches required: [`minimumNumberOfTouches`](https://developer.apple.com/documentation/uikit/uipangesturerecognizer/1621208-minimumnumberoftouches)
    ///
    /// Set the maximum number of touches recognized: [`maximumNumberOfTouches`](https://developer.apple.com/documentation/uikit/uipangesturerecognizer/1621208-maximumnumberoftouches)
    fn recognize_pan_gesture(
        &self,
        should_recognize: bool,
        minimum_number_of_touches: u8,
        maximum_number_of_touches: u8,
    );

    /// Sets whether the [`Window`] should recognize double tap gestures.
    ///
    /// The default is to not recognize gestures.
    fn recognize_doubletap_gesture(&self, should_recognize: bool);

    /// Sets whether the [`Window`] should recognize rotation gestures.
    ///
    /// The default is to not recognize gestures.
    fn recognize_rotation_gesture(&self, should_recognize: bool);
}

impl WindowExtIOS for Window {
    #[inline]
    fn set_scale_factor(&self, scale_factor: f64) {
        self.window.maybe_queue_on_main(move |w| w.set_scale_factor(scale_factor))
    }

    #[inline]
    fn set_valid_orientations(&self, valid_orientations: ValidOrientations) {
        self.window.maybe_queue_on_main(move |w| w.set_valid_orientations(valid_orientations))
    }

    #[inline]
    fn set_prefers_home_indicator_hidden(&self, hidden: bool) {
        self.window.maybe_queue_on_main(move |w| w.set_prefers_home_indicator_hidden(hidden))
    }

    #[inline]
    fn set_preferred_screen_edges_deferring_system_gestures(&self, edges: ScreenEdge) {
        self.window.maybe_queue_on_main(move |w| {
            w.set_preferred_screen_edges_deferring_system_gestures(edges)
        })
    }

    #[inline]
    fn set_prefers_status_bar_hidden(&self, hidden: bool) {
        self.window.maybe_queue_on_main(move |w| w.set_prefers_status_bar_hidden(hidden))
    }

    #[inline]
    fn set_preferred_status_bar_style(&self, status_bar_style: StatusBarStyle) {
        self.window.maybe_queue_on_main(move |w| w.set_preferred_status_bar_style(status_bar_style))
    }

    #[inline]
    fn recognize_pinch_gesture(&self, should_recognize: bool) {
        self.window.maybe_queue_on_main(move |w| w.recognize_pinch_gesture(should_recognize));
    }

    #[inline]
    fn recognize_pan_gesture(
        &self,
        should_recognize: bool,
        minimum_number_of_touches: u8,
        maximum_number_of_touches: u8,
    ) {
        self.window.maybe_queue_on_main(move |w| {
            w.recognize_pan_gesture(
                should_recognize,
                minimum_number_of_touches,
                maximum_number_of_touches,
            )
        });
    }

    #[inline]
    fn recognize_doubletap_gesture(&self, should_recognize: bool) {
        self.window.maybe_queue_on_main(move |w| w.recognize_doubletap_gesture(should_recognize));
    }

    #[inline]
    fn recognize_rotation_gesture(&self, should_recognize: bool) {
        self.window.maybe_queue_on_main(move |w| w.recognize_rotation_gesture(should_recognize));
    }
}

/// Additional methods on [`WindowAttributes`] that are specific to iOS.
pub trait WindowAttributesExtIOS {
    /// Sets the [`contentScaleFactor`] of the underlying [`UIWindow`] to `scale_factor`.
    ///
    /// The default value is device dependent, and it's recommended GLES or Metal applications set
    /// this to [`MonitorHandle::scale_factor()`].
    ///
    /// [`UIWindow`]: https://developer.apple.com/documentation/uikit/uiwindow?language=objc
    /// [`contentScaleFactor`]: https://developer.apple.com/documentation/uikit/uiview/1622657-contentscalefactor?language=objc
    fn with_scale_factor(self, scale_factor: f64) -> Self;

    /// Sets the valid orientations for the [`Window`].
    ///
    /// The default value is [`ValidOrientations::LandscapeAndPortrait`].
    ///
    /// This sets the initial value returned by
    /// [`-[UIViewController supportedInterfaceOrientations]`](https://developer.apple.com/documentation/uikit/uiviewcontroller/1621435-supportedinterfaceorientations?language=objc).
    fn with_valid_orientations(self, valid_orientations: ValidOrientations) -> Self;

    /// Sets whether the [`Window`] prefers the home indicator hidden.
    ///
    /// The default is to prefer showing the home indicator.
    ///
    /// This sets the initial value returned by
    /// [`-[UIViewController prefersHomeIndicatorAutoHidden]`](https://developer.apple.com/documentation/uikit/uiviewcontroller/2887510-prefershomeindicatorautohidden?language=objc).
    ///
    /// This only has an effect on iOS 11.0+.
    fn with_prefers_home_indicator_hidden(self, hidden: bool) -> Self;

    /// Sets the screen edges for which the system gestures will take a lower priority than the
    /// application's touch handling.
    ///
    /// This sets the initial value returned by
    /// [`-[UIViewController preferredScreenEdgesDeferringSystemGestures]`](https://developer.apple.com/documentation/uikit/uiviewcontroller/2887512-preferredscreenedgesdeferringsys?language=objc).
    ///
    /// This only has an effect on iOS 11.0+.
    fn with_preferred_screen_edges_deferring_system_gestures(self, edges: ScreenEdge) -> Self;

    /// Sets whether the [`Window`] prefers the status bar hidden.
    ///
    /// The default is to prefer showing the status bar.
    ///
    /// This sets the initial value returned by
    /// [`-[UIViewController prefersStatusBarHidden]`](https://developer.apple.com/documentation/uikit/uiviewcontroller/1621440-prefersstatusbarhidden?language=objc).
    fn with_prefers_status_bar_hidden(self, hidden: bool) -> Self;

    /// Sets the style of the [`Window`]'s status bar.
    ///
    /// The default is system-defined.
    ///
    /// This sets the initial value returned by
    /// [`-[UIViewController preferredStatusBarStyle]`](https://developer.apple.com/documentation/uikit/uiviewcontroller/1621416-preferredstatusbarstyle?language=objc),
    fn with_preferred_status_bar_style(self, status_bar_style: StatusBarStyle) -> Self;
}

impl WindowAttributesExtIOS for WindowAttributes {
    #[inline]
    fn with_scale_factor(mut self, scale_factor: f64) -> Self {
        self.platform_specific.scale_factor = Some(scale_factor);
        self
    }

    #[inline]
    fn with_valid_orientations(mut self, valid_orientations: ValidOrientations) -> Self {
        self.platform_specific.valid_orientations = valid_orientations;
        self
    }

    #[inline]
    fn with_prefers_home_indicator_hidden(mut self, hidden: bool) -> Self {
        self.platform_specific.prefers_home_indicator_hidden = hidden;
        self
    }

    #[inline]
    fn with_preferred_screen_edges_deferring_system_gestures(mut self, edges: ScreenEdge) -> Self {
        self.platform_specific.preferred_screen_edges_deferring_system_gestures = edges;
        self
    }

    #[inline]
    fn with_prefers_status_bar_hidden(mut self, hidden: bool) -> Self {
        self.platform_specific.prefers_status_bar_hidden = hidden;
        self
    }

    #[inline]
    fn with_preferred_status_bar_style(mut self, status_bar_style: StatusBarStyle) -> Self {
        self.platform_specific.preferred_status_bar_style = status_bar_style;
        self
    }
}

/// Additional methods on [`MonitorHandle`] that are specific to iOS.
pub trait MonitorHandleExtIOS {
    /// Returns a pointer to the [`UIScreen`] that is used by this monitor.
    ///
    /// [`UIScreen`]: https://developer.apple.com/documentation/uikit/uiscreen?language=objc
    fn ui_screen(&self) -> *mut c_void;

    /// Returns the preferred [`VideoModeHandle`] for this monitor.
    ///
    /// This translates to a call to [`-[UIScreen preferredMode]`](https://developer.apple.com/documentation/uikit/uiscreen/1617823-preferredmode?language=objc).
    fn preferred_video_mode(&self) -> VideoModeHandle;
}

impl MonitorHandleExtIOS for MonitorHandle {
    #[inline]
    fn ui_screen(&self) -> *mut c_void {
        // SAFETY: The marker is only used to get the pointer of the screen
        let mtm = unsafe { objc2_foundation::MainThreadMarker::new_unchecked() };
        objc2::rc::Retained::as_ptr(self.inner.ui_screen(mtm)) as *mut c_void
    }

    #[inline]
    fn preferred_video_mode(&self) -> VideoModeHandle {
        VideoModeHandle { video_mode: self.inner.preferred_video_mode() }
    }
}

/// Valid orientations for a particular [`Window`].
#[derive(Default, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ValidOrientations {
    /// Excludes `PortraitUpsideDown` on iphone
    #[default]
    LandscapeAndPortrait,

    Landscape,

    /// Excludes `PortraitUpsideDown` on iphone
    Portrait,
}

/// The device [idiom].
///
/// [idiom]: https://developer.apple.com/documentation/uikit/uidevice/1620037-userinterfaceidiom?language=objc
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Idiom {
    Unspecified,

    /// iPhone and iPod touch.
    Phone,

    /// iPad.
    Pad,

    /// tvOS and Apple TV.
    TV,
    CarPlay,
}

bitflags::bitflags! {
    /// The [edges] of a screen.
    ///
    /// [edges]: https://developer.apple.com/documentation/uikit/uirectedge?language=objc
    #[derive(Default, Debug, Clone, Copy, PartialEq, Eq, Hash)]
    pub struct ScreenEdge: u8 {
        const NONE   = 0;
        const TOP    = 1 << 0;
        const LEFT   = 1 << 1;
        const BOTTOM = 1 << 2;
        const RIGHT  = 1 << 3;
        const ALL = ScreenEdge::TOP.bits() | ScreenEdge::LEFT.bits()
            | ScreenEdge::BOTTOM.bits() | ScreenEdge::RIGHT.bits();
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum StatusBarStyle {
    #[default]
    Default,
    LightContent,
    DarkContent,
}

/// A lifecycle transition belonging to one persistent UIKit scene session.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SceneEventKind {
    /// A session connected, possibly after a temporary disconnection.
    Connected,
    /// The scene became active and may accept input.
    Active,
    /// The scene stopped accepting input; another scene may still be active.
    Inactive,
    /// The scene entered the background. Checkpoint work before suspension.
    Background,
    /// UIKit detached the scene. The session can reconnect and must not be discarded.
    Disconnected,
    /// The user discarded the session, including discards delivered at a later launch.
    Discarded,
    /// UIKit rejected a `request_close_scene` call for this session.
    CloseFailed,
}

/// One scene event. The session identifier survives scene disconnection and app relaunch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SceneEvent {
    /// `UISceneSession.persistentIdentifier`, not a window pointer or a process-local index.
    pub session_id: String,
    /// The observed UIKit transition.
    pub kind: SceneEventKind,
}

/// Opt into independent UIKit scenes and winit's application delegate for session discards.
/// Call on the main thread before running the event loop. Do not combine with a custom app delegate.
pub fn enable_scene_windows() {
    if objc2_foundation::MainThreadMarker::new().is_some() {
        crate::platform_impl::scene::enable_scene_windows();
    }
}

/// Connected window scene identifiers. Disconnected sessions deliberately remain recoverable.
pub fn connected_scene_sessions() -> Vec<String> {
    crate::platform_impl::scene::connected_sessions()
}

/// Consume the scene notifications delivered since the previous call on the main thread.
/// An integration should have one consumer and route events by `session_id`.
pub fn take_scene_events() -> Vec<SceneEvent> {
    crate::platform_impl::scene::take_events()
}

/// Create/update a particular session's native windows within `f` on the main thread.
/// Scopes can nest, and the previous scene is restored even if the callback unwinds.
pub fn with_scene_session<R>(session_id: &str, f: impl FnOnce() -> R) -> R {
    crate::platform_impl::scene::with_session(session_id, f)
}

/// Lossless filesystem-safe encoding of a persistent scene identifier.
/// Unlike a hash or character replacement, distinct identifiers cannot share recovery storage.
pub fn scene_storage_key(session_id: &str) -> String {
    use std::fmt::Write as _;
    let mut encoded = String::with_capacity(session_id.len() * 2);
    for byte in session_id.as_bytes() {
        let _ = write!(encoded, "{byte:02x}");
    }
    encoded
}

/// Ask UIKit to create another independently managed window scene (iOS 17+).
/// Success means the request was submitted, not that UIKit has connected the scene yet.
pub fn request_new_scene() -> Result<(), String> {
    use objc2_foundation::{MainThreadMarker, NSError};
    use objc2_ui_kit::{UIApplication, UISceneSessionActivationRequest};
    let mtm = MainThreadMarker::new().ok_or("A scene must be requested on the main thread")?;
    let application = UIApplication::sharedApplication(mtm);
    // SAFETY: UIKit scene APIs are accessed on the checked main thread.
    if !unsafe { application.supportsMultipleScenes() } {
        return Err("The application does not support multiple window scenes".into());
    }
    let error = block2::RcBlock::new(|error: std::ptr::NonNull<NSError>| {
        // SAFETY: UIKit supplies a live NSError for the duration of this callback.
        tracing::error!("UIKit could not open a window: {}", unsafe {
            error.as_ref()
        });
    });
    // SAFETY: This is an iOS 17+ API; the requesting host opts into that deployment target.
    unsafe {
        let request = UISceneSessionActivationRequest::request();
        application.activateSceneSessionForRequest_errorHandler(&request, Some(&error));
    }
    Ok(())
}

/// Ask UIKit to discard a session after the host has handled unsaved changes.
/// The final `Discarded` notification, not this request, establishes that it closed.
pub fn request_close_scene(session_id: &str) -> Result<(), String> {
    use objc2_foundation::{MainThreadMarker, NSError};
    use objc2_ui_kit::UIApplication;
    let mtm = MainThreadMarker::new().ok_or("A scene must be closed on the main thread")?;
    let application = UIApplication::sharedApplication(mtm);
    // SAFETY: UIKit owns the session set, accessed on the checked main thread.
    let sessions = unsafe { application.openSessions() };
    let session = sessions
        .iter()
        .find(|session| {
            // SAFETY: Each object is a UISceneSession from UIKit's typed set.
            unsafe { session.persistentIdentifier() }.to_string() == session_id
        })
        .ok_or("The window session is no longer open")?;
    let failed_id = session_id.to_owned();
    let error = block2::RcBlock::new(move |error: std::ptr::NonNull<NSError>| {
        // SAFETY: UIKit supplies a live NSError for the duration of this callback.
        tracing::error!("UIKit could not close a window: {}", unsafe {
            error.as_ref()
        });
        let id = failed_id.clone();
        objc2_foundation::run_on_main(move |mtm| {
            crate::platform_impl::scene::record_close_failed(mtm, id);
        });
    });
    // SAFETY: Session and block remain live through the call; UIKit retains the completion block.
    unsafe {
        application.requestSceneSessionDestruction_options_errorHandler(session, None, Some(&error))
    };
    Ok(())
}

/// A finite UIKit background-execution lease for an already-started asynchronous checkpoint.
/// It is `Send`: a worker may drop it without synchronously waiting for the main thread.
/// UIKit expiration and explicit completion end the underlying task at most once.
#[derive(Debug)]
pub struct BackgroundTask {
    identifier: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    expired: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

impl BackgroundTask {
    /// Begin on the main thread before starting a checkpoint worker.
    /// `None` means UIKit did not grant background time; periodic recovery still matters.
    pub fn begin(name: &str) -> Option<Self> {
        use objc2_foundation::{MainThreadMarker, NSString};
        use objc2_ui_kit::{UIApplication, UIBackgroundTaskInvalid};
        use std::sync::{
            atomic::{AtomicBool, AtomicUsize, Ordering},
            Arc,
        };
        let mtm = MainThreadMarker::new()?;
        // SAFETY: UIKit's process-lifetime constant.
        let invalid = unsafe { UIBackgroundTaskInvalid };
        let identifier = Arc::new(AtomicUsize::new(invalid));
        let expired = Arc::new(AtomicBool::new(false));
        let expiry_identifier = identifier.clone();
        let expiry_flag = expired.clone();
        let handler = block2::RcBlock::new(move || {
            expiry_flag.store(true, Ordering::Release);
            Self::end_on_main(&expiry_identifier);
        });
        let name = NSString::from_str(name);
        // SAFETY: The checked main thread starts a UIKit task. UIKit copies its expiration block.
        let id = unsafe {
            UIApplication::sharedApplication(mtm)
                .beginBackgroundTaskWithName_expirationHandler(Some(&name), Some(&handler))
        };
        if id == invalid {
            return None;
        }
        identifier.store(id, Ordering::Release);
        Some(Self {
            identifier,
            expired,
        })
    }

    /// Whether UIKit's finite background allowance has expired.
    pub fn expired(&self) -> bool {
        self.expired.load(std::sync::atomic::Ordering::Acquire)
    }

    /// Finish the lease. Equivalent to dropping it on any thread.
    pub fn finish(self) {}

    fn end_on_main(identifier: &std::sync::atomic::AtomicUsize) {
        use objc2_foundation::MainThreadMarker;
        use objc2_ui_kit::{UIApplication, UIBackgroundTaskInvalid};
        let Some(mtm) = MainThreadMarker::new() else {
            return;
        };
        // SAFETY: UIKit's process-lifetime constant; actual API access is checked main-thread-only.
        let invalid = unsafe { UIBackgroundTaskInvalid };
        let id = identifier.swap(invalid, std::sync::atomic::Ordering::AcqRel);
        if id != invalid {
            // SAFETY: This identifier was granted by UIKit and atomically consumed exactly once.
            unsafe { UIApplication::sharedApplication(mtm).endBackgroundTask(id) };
        }
    }
}

impl Drop for BackgroundTask {
    fn drop(&mut self) {
        if objc2_foundation::MainThreadMarker::new().is_some() {
            Self::end_on_main(&self.identifier);
        } else {
            let identifier = self.identifier.clone();
            let block = block2::RcBlock::new(move || Self::end_on_main(&identifier));
            // SAFETY: NSOperationQueue copies the block. It captures only Send atomic state;
            // UIKit access happens after end_on_main checks the actual executing main thread.
            unsafe {
                objc2_foundation::NSOperationQueue::mainQueue().addOperationWithBlock(&block)
            };
        }
    }
}

#[cfg(test)]
mod scene_tests {
    use super::scene_storage_key;

    #[test]
    fn persistent_scene_storage_does_not_alias_or_escape_its_directory() {
        let ids = [
            "session/one",
            "session-one",
            "session_one",
            "../one",
            "é",
            "e",
            "A",
            "a",
        ];
        let keys: std::collections::BTreeSet<_> =
            ids.iter().map(|id| scene_storage_key(id)).collect();
        assert_eq!(keys.len(), ids.len());
        assert!(keys
            .iter()
            .all(|key| key.bytes().all(|byte| byte.is_ascii_hexdigit())));
        assert_eq!(scene_storage_key("A/B"), "412f42");
    }
}
