//! SolidCraft: single-window UIKit scene lifecycle (required when linked with the iOS 27 SDK).
//! Like the existing application lifecycle bridge, this observes UIKit notifications instead
//! of taking over the application's delegate. Hosts opt in with UIApplicationSceneManifest.

use std::cell::{Cell, RefCell};

use objc2::rc::Retained;
use objc2_foundation::{
    MainThreadMarker, NSNotification, NSNotificationCenter, NSObject, NSObjectProtocol,
};
use objc2_ui_kit::{
    UIApplication, UISceneDidActivateNotification, UISceneDidDisconnectNotification,
    UISceneDidEnterBackgroundNotification, UISceneWillConnectNotification,
    UISceneWillDeactivateNotification, UIWindow, UIWindowScene,
};

use super::app_state::{self, EventWrapper};
use super::notification_center::create_observer;
use super::window::WinitUIWindow;
use crate::event::{Event, WindowEvent};
use crate::window::WindowId;

thread_local! {
    static ADOPTED: Cell<bool> = const { Cell::new(false) };
    static DISCONNECTED: RefCell<Vec<Retained<UIWindow>>> = const { RefCell::new(Vec::new()) };
    static CURRENT: RefCell<Option<Retained<UIWindowScene>>> = const { RefCell::new(None) };
}

pub(super) fn adopted() -> bool {
    ADOPTED.with(Cell::get)
}

pub(super) fn current() -> Option<Retained<UIWindowScene>> {
    CURRENT.with(|scene| scene.borrow().clone())
}

fn window_scene(notification: &NSNotification) -> Option<Retained<UIWindowScene>> {
    // UIKit documents the notification's object as a UIScene. Only a window scene owns a view.
    let object = unsafe { notification.object() }?;
    // SAFETY: UIKit documents a UIScene, which inherits NSObject.
    let object: Retained<NSObject> = unsafe { Retained::cast(object) };
    if !object.is_kind_of::<UIWindowScene>() {
        return None;
    }
    // SAFETY: The dynamic class was checked above; the notification retains its scene.
    Some(unsafe { Retained::cast(object) })
}

fn is_current(scene: &UIWindowScene) -> bool {
    current().is_some_and(|active| std::ptr::eq(&*active, scene))
}

fn occluded(scene: &UIWindowScene, value: bool, mtm: MainThreadMarker) {
    // SAFETY: Scene notifications are delivered on UIKit's main thread.
    let windows = unsafe { scene.windows() };
    let events = windows.iter().filter_map(|window| {
        if !window.is_kind_of::<WinitUIWindow>() {
            return None;
        }
        // SAFETY: The dynamic class was checked above.
        let window = unsafe { &*(window as *const _ as *const WinitUIWindow) };
        Some(EventWrapper::StaticEvent(Event::WindowEvent {
            window_id: WindowId(window.id()),
            event: WindowEvent::Occluded(value),
        }))
    });
    app_state::handle_nonuser_events(mtm, events);
}

pub(super) fn observers(
    center: &NSNotificationCenter,
    mtm: MainThreadMarker,
) -> Vec<Retained<NSObject>> {
    vec![
        create_observer(center, unsafe { UISceneWillConnectNotification }, move |notification| {
            let Some(scene) = window_scene(notification) else {
                return;
            };
            ADOPTED.with(|adopted| adopted.set(true));
            CURRENT.with(|current| *current.borrow_mut() = Some(scene.clone()));
            // UIWindow.windowScene is weak. Keep and explicitly reattach windows from the old
            // scene; UIApplication.windows need not contain them after disconnection.
            let disconnected =
                DISCONNECTED.with(|windows| std::mem::take(&mut *windows.borrow_mut()));
            for window in disconnected {
                // SAFETY: Both are main-thread UIKit objects from this app's single scene.
                unsafe { window.setWindowScene(Some(&scene)) };
            }
            // Reattach a retained window when the single scene reconnects, and attach windows
            // a host created before UIApplicationMain. Newly created windows read current().
            #[allow(deprecated)]
            for window in UIApplication::sharedApplication(mtm).windows().iter() {
                if window.is_kind_of::<WinitUIWindow>() {
                    // SAFETY: The scene and window belong to the same application/main thread.
                    unsafe { window.setWindowScene(Some(&scene)) };
                }
            }
        }),
        create_observer(center, unsafe { UISceneDidActivateNotification }, move |notification| {
            if let Some(scene) = window_scene(notification).filter(|scene| is_current(scene)) {
                app_state::handle_nonuser_event(mtm, EventWrapper::StaticEvent(Event::Resumed));
                // The key window and safe-area insets are available once activation completes.
                // WillEnterForeground can still report Background and would cache zero insets.
                occluded(&scene, false, mtm);
            }
        }),
        create_observer(
            center,
            unsafe { UISceneWillDeactivateNotification },
            move |notification| {
                if window_scene(notification).is_some_and(|scene| is_current(&scene)) {
                    app_state::handle_nonuser_event(
                        mtm,
                        EventWrapper::StaticEvent(Event::Suspended),
                    );
                }
            },
        ),
        create_observer(
            center,
            unsafe { UISceneDidEnterBackgroundNotification },
            move |notification| {
                if let Some(scene) = window_scene(notification).filter(|scene| is_current(scene)) {
                    occluded(&scene, true, mtm);
                }
            },
        ),
        create_observer(center, unsafe { UISceneDidDisconnectNotification }, move |notification| {
            if let Some(scene) = window_scene(notification).filter(|scene| is_current(scene)) {
                // SAFETY: The disconnect notification still owns the live main-thread scene.
                let windows = unsafe { scene.windows() };
                let retained = windows
                    .iter_retained()
                    .filter(|window| window.is_kind_of::<WinitUIWindow>())
                    .collect();
                DISCONNECTED.with(|windows| *windows.borrow_mut() = retained);
                CURRENT.with(|scene| *scene.borrow_mut() = None);
            }
        }),
    ]
}
