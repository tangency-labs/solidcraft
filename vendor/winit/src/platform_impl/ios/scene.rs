//! UIKit scene lifecycle. Each persistent session owns its windows across disconnection.
//! Multi-window hosts explicitly opt into the small application delegate used for discards;
//! other hosts keep winit's notification-only lifecycle and their own application delegate.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, VecDeque};

use objc2::rc::Retained;
use objc2::{declare_class, mutability, ClassType, DeclaredClass};
use objc2_foundation::{
    MainThreadMarker, NSNotification, NSNotificationCenter, NSObject, NSObjectProtocol, NSSet,
    NSString,
};
use objc2_ui_kit::{
    UIApplication, UIApplicationDelegate, UIKeyboardDidChangeFrameNotification,
    UISceneDidActivateNotification, UISceneDidDisconnectNotification,
    UISceneDidEnterBackgroundNotification, UISceneSession, UISceneWillConnectNotification,
    UISceneWillDeactivateNotification, UIWindow, UIWindowScene,
};

use super::app_state::{self, EventWrapper};
use super::notification_center::create_observer;
use super::window::WinitUIWindow;
use crate::event::{Event, WindowEvent};
use crate::platform::ios::{SceneEvent, SceneEventKind};
use crate::window::WindowId;

#[derive(Default)]
struct Session {
    scene: Option<Retained<UIWindowScene>>,
    disconnected_windows: Vec<Retained<UIWindow>>,
    active: bool,
}

thread_local! {
    static ADOPTED: Cell<bool> = const { Cell::new(false) };
    static MULTI_WINDOW: Cell<bool> = const { Cell::new(false) };
    static SESSIONS: RefCell<BTreeMap<String, Session>> = const { RefCell::new(BTreeMap::new()) };
    static EVENTS: RefCell<VecDeque<SceneEvent>> = const { RefCell::new(VecDeque::new()) };
    static SCOPE: RefCell<Option<String>> = const { RefCell::new(None) };
}

pub(crate) fn enable_scene_windows() {
    MULTI_WINDOW.with(|enabled| enabled.set(true));
}

pub(super) fn adopted() -> bool {
    ADOPTED.with(Cell::get)
}

pub(super) fn current() -> Option<Retained<UIWindowScene>> {
    SCOPE.with(|scope| {
        SESSIONS.with(|sessions| {
            let sessions = sessions.borrow();
            if let Some(id) = scope.borrow().as_ref() {
                return sessions.get(id).and_then(|session| session.scene.clone());
            }
            sessions
                .values()
                .find(|session| session.active)
                .or_else(|| sessions.values().find(|session| session.scene.is_some()))
                .and_then(|session| session.scene.clone())
        })
    })
}

pub(crate) fn connected_sessions() -> Vec<String> {
    SESSIONS.with(|sessions| {
        sessions
            .borrow()
            .iter()
            .filter(|(_, session)| session.scene.is_some())
            .map(|(id, _)| id.clone())
            .collect()
    })
}

pub(crate) fn take_events() -> Vec<SceneEvent> {
    EVENTS.with(|events| events.borrow_mut().drain(..).collect())
}

pub(crate) fn with_session<R>(id: &str, f: impl FnOnce() -> R) -> R {
    struct Scope(Option<String>);
    impl Drop for Scope {
        fn drop(&mut self) {
            SCOPE.with(|scope| *scope.borrow_mut() = self.0.take());
        }
    }
    let _scope = Scope(SCOPE.with(|scope| scope.replace(Some(id.to_owned()))));
    f()
}

fn record(id: String, kind: SceneEventKind) {
    EVENTS.with(|events| {
        events.borrow_mut().push_back(SceneEvent {
            session_id: id,
            kind,
        })
    });
}

pub(crate) fn record_close_failed(mtm: MainThreadMarker, id: String) {
    record(id.clone(), SceneEventKind::CloseFailed);
    let scene = SESSIONS.with(|sessions| {
        sessions
            .borrow()
            .get(&id)
            .and_then(|session| session.scene.clone())
    });
    if let Some(scene) = scene {
        send_window_event(&scene, WindowEvent::RedrawRequested, mtm);
    }
}

fn identifier(scene: &UIWindowScene) -> String {
    // SAFETY: All callers have checked UIKit's main thread before accessing scene objects.
    unsafe { scene.session().persistentIdentifier().to_string() }
}

fn window_scene(notification: &NSNotification) -> Option<Retained<UIWindowScene>> {
    MainThreadMarker::new()?;
    // UIKit documents the notification's object as a UIScene, which inherits NSObject.
    let object = unsafe { notification.object() }?;
    // SAFETY: The object type is guaranteed by UIKit's scene notifications.
    let object: Retained<NSObject> = unsafe { Retained::cast(object) };
    if !object.is_kind_of::<UIWindowScene>() {
        return None;
    }
    // SAFETY: The dynamic class was checked above; the notification retains its scene.
    Some(unsafe { Retained::cast(object) })
}

fn window_events(
    windows: impl IntoIterator<Item = Retained<UIWindow>>,
    event: WindowEvent,
) -> Vec<EventWrapper> {
    windows
        .into_iter()
        .filter_map(|window| {
            if !window.is_kind_of::<WinitUIWindow>() {
                return None;
            }
            // SAFETY: The dynamic class was checked above.
            let window: Retained<WinitUIWindow> = unsafe { Retained::cast(window) };
            Some(EventWrapper::StaticEvent(Event::WindowEvent {
                window_id: WindowId(window.id()),
                event: event.clone(),
            }))
        })
        .collect()
}

fn send_window_event(scene: &UIWindowScene, event: WindowEvent, mtm: MainThreadMarker) {
    // SAFETY: Scene notifications are checked to be on UIKit's main thread.
    let windows = unsafe { scene.windows() };
    let events = window_events(windows.iter_retained(), event);
    app_state::handle_nonuser_events(mtm, events);
}

// A disconnect can be caused by memory pressure. Only this application-delegate callback
// means the user discarded a session; UIKit also delivers past discards at the next launch.
declare_class!(
    struct WinitSceneApplicationDelegate;

    unsafe impl ClassType for WinitSceneApplicationDelegate {
        type Super = NSObject;
        type Mutability = mutability::MainThreadOnly;
        const NAME: &'static str = "WinitSceneApplicationDelegate";
    }
    impl DeclaredClass for WinitSceneApplicationDelegate {}
    unsafe impl NSObjectProtocol for WinitSceneApplicationDelegate {}
    unsafe impl UIApplicationDelegate for WinitSceneApplicationDelegate {
        #[method(application:didDiscardSceneSessions:)]
        fn discarded(&self, _application: &UIApplication, sessions: &NSSet<UISceneSession>) {
            let Some(mtm) = MainThreadMarker::new() else { return };
            let mut events = Vec::new();
            for session in sessions {
                // SAFETY: UIKit passed live sessions on its main thread.
                let id = unsafe { session.persistentIdentifier().to_string() };
                record(id.clone(), SceneEventKind::Discarded);
                let removed = SESSIONS.with(|sessions| sessions.borrow_mut().remove(&id));
                if let Some(removed) = removed {
                    let windows = if let Some(scene) = removed.scene {
                        // SAFETY: This scene belongs to the discarded main-thread session.
                        unsafe { scene.windows() }.iter_retained().collect()
                    } else {
                        removed.disconnected_windows
                    };
                    events.extend(window_events(windows, WindowEvent::Destroyed));
                }
            }
            app_state::handle_nonuser_events(mtm, events);
        }
    }
);

pub(super) fn application_delegate_class_name() -> Option<Retained<NSString>> {
    MULTI_WINDOW.with(|enabled| enabled.get()).then(|| {
        // Register the Objective-C class before UIApplicationMain looks it up by name.
        let _ = WinitSceneApplicationDelegate::class();
        NSString::from_str(WinitSceneApplicationDelegate::NAME)
    })
}

pub(super) fn observers(
    center: &NSNotificationCenter,
    _mtm: MainThreadMarker,
) -> Vec<Retained<NSObject>> {
    vec![
        create_observer(
            center,
            unsafe { UISceneWillConnectNotification },
            move |notification| {
                let Some(mtm) = MainThreadMarker::new() else {
                    return;
                };
                let Some(scene) = window_scene(notification) else {
                    return;
                };
                let id = identifier(&scene);
                let first = !ADOPTED.with(|adopted| adopted.replace(true));
                let disconnected = SESSIONS.with(|sessions| {
                    let mut sessions = sessions.borrow_mut();
                    let session = sessions.entry(id.clone()).or_default();
                    session.scene = Some(scene.clone());
                    std::mem::take(&mut session.disconnected_windows)
                });
                for window in disconnected {
                    // SAFETY: Reattach only windows owned by this exact persistent session.
                    unsafe { window.setWindowScene(Some(&scene)) };
                }
                if first {
                    // Adopt legacy windows created before UIApplicationMain once. Never move a
                    // window already attached to another scene when an additional scene connects.
                    #[allow(deprecated)]
                    for window in UIApplication::sharedApplication(mtm).windows().iter() {
                        if window.is_kind_of::<WinitUIWindow>()
                            && unsafe { window.windowScene() }.is_none()
                        {
                            // SAFETY: Both UIKit objects belong to this application's main thread.
                            unsafe { window.setWindowScene(Some(&scene)) };
                        }
                    }
                }
                record(id, SceneEventKind::Connected);
            },
        ),
        create_observer(
            center,
            unsafe { UISceneDidActivateNotification },
            move |notification| {
                let Some(mtm) = MainThreadMarker::new() else {
                    return;
                };
                let Some(scene) = window_scene(notification) else {
                    return;
                };
                let id = identifier(&scene);
                SESSIONS.with(|sessions| {
                    if let Some(session) = sessions.borrow_mut().get_mut(&id) {
                        session.active = true;
                    }
                });
                record(id, SceneEventKind::Active);
                // Winit permits redundant Resumed events; this also creates newly connected windows.
                app_state::handle_nonuser_event(mtm, EventWrapper::StaticEvent(Event::Resumed));
                send_window_event(&scene, WindowEvent::Occluded(false), mtm);
            },
        ),
        create_observer(
            center,
            unsafe { UISceneWillDeactivateNotification },
            move |notification| {
                let Some(mtm) = MainThreadMarker::new() else {
                    return;
                };
                let Some(scene) = window_scene(notification) else {
                    return;
                };
                let id = identifier(&scene);
                let any_active = SESSIONS.with(|sessions| {
                    let mut sessions = sessions.borrow_mut();
                    if let Some(session) = sessions.get_mut(&id) {
                        session.active = false;
                    }
                    sessions.values().any(|session| session.active)
                });
                record(id, SceneEventKind::Inactive);
                send_window_event(&scene, WindowEvent::Focused(false), mtm);
                if !any_active {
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
                let Some(mtm) = MainThreadMarker::new() else {
                    return;
                };
                if let Some(scene) = window_scene(notification) {
                    record(identifier(&scene), SceneEventKind::Background);
                    send_window_event(&scene, WindowEvent::Occluded(true), mtm);
                }
            },
        ),
        create_observer(
            center,
            unsafe { UISceneDidDisconnectNotification },
            move |notification| {
                let Some(mtm) = MainThreadMarker::new() else {
                    return;
                };
                let Some(scene) = window_scene(notification) else {
                    return;
                };
                let id = identifier(&scene);
                // UIWindow.windowScene is weak. Keep each session's windows until reconnect/discard.
                let retained = unsafe { scene.windows() }
                    .iter_retained()
                    .filter(|window| window.is_kind_of::<WinitUIWindow>())
                    .collect();
                SESSIONS.with(|sessions| {
                    if let Some(session) = sessions.borrow_mut().get_mut(&id) {
                        session.disconnected_windows = retained;
                        session.scene = None;
                        session.active = false;
                    }
                });
                record(id, SceneEventKind::Disconnected);
                send_window_event(&scene, WindowEvent::Occluded(true), mtm);
            },
        ),
        create_observer(
            center,
            unsafe { UIKeyboardDidChangeFrameNotification },
            move |_| {
                let Some(mtm) = MainThreadMarker::new() else {
                    return;
                };
                // The focused keyboard may belong to any scene, not the most recently created one.
                let scenes: Vec<_> = SESSIONS.with(|sessions| {
                    sessions
                        .borrow()
                        .values()
                        .filter_map(|session| session.scene.clone())
                        .collect()
                });
                for scene in scenes {
                    send_window_event(&scene, WindowEvent::RedrawRequested, mtm);
                }
            },
        ),
    ]
}
