//! WebHID browser adapter. Permissions and reports stay local to this origin.
use super::*;
use js_sys::{Array, Function, Promise, Reflect};
use solidcraft_ui_egui::pen_detection::Reply;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use wasm_bindgen::{JsCast, JsValue, closure::Closure};
use wasm_bindgen_futures::JsFuture;

const STORAGE: &str = "solidcraft.pen.permission-descriptor.v1";

struct Candidate {
    device: JsValue,
    descriptor: String,
    caps: Capabilities,
    signals: Vec<Signal>,
}

fn get(value: &JsValue, name: &str) -> Result<JsValue, JsValue> {
    Reflect::get(value, &name.into())
}

fn call(value: &JsValue, name: &str) -> Result<Promise, JsValue> {
    get(value, name)?.dyn_into::<Function>()?.call0(value)?.dyn_into()
}

fn candidates(devices: JsValue) -> Vec<Candidate> {
    Array::from(&devices)
        .iter()
        .take(32)
        .filter_map(|device| {
            let descriptor = js_sys::JSON::stringify(&get(&device, "collections").ok()?).ok()?.as_string()?;
            let caps = super::descriptor(&descriptor)?;
            let signals = signals(&descriptor);
            Some(Candidate { device, descriptor, caps, signals })
        })
        .collect()
}

fn remember(window: &web_sys::Window, candidate: &Candidate) {
    if let Ok(Some(storage)) = window.local_storage() {
        let _ = storage.set_item(STORAGE, &candidate.descriptor);
    }
}

fn now(window: &web_sys::Window) -> f64 {
    window.performance().map_or(f64::NAN, |p| p.now())
}

async fn delay(window: &web_sys::Window, millis: i32) {
    let promise = Promise::new(&mut |resolve, _| {
        if window.set_timeout_with_callback_and_timeout_and_arguments_0(&resolve, millis).is_err() {
            let _ = resolve.call0(&JsValue::NULL);
        }
    });
    let _ = JsFuture::from(promise).await;
}

/// Dropping a probe removes every input listener, even when there is no match.
struct Listener {
    target: web_sys::EventTarget,
    name: &'static str,
    callback: Closure<dyn FnMut(web_sys::Event)>,
}

impl Listener {
    fn new(target: web_sys::EventTarget, name: &'static str, callback: impl FnMut(web_sys::Event) + 'static) -> Option<Self> {
        let callback = Closure::new(callback);
        target
            .add_event_listener_with_callback_and_bool(
                name,
                callback.as_ref().unchecked_ref(),
                matches!(name, "pointerdown" | "pointerup" | "pointercancel"),
            )
            .ok()?;
        Some(Self { target, name, callback })
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        let _ = self.target.remove_event_listener_with_callback_and_bool(
            self.name,
            self.callback.as_ref().unchecked_ref(),
            matches!(self.name, "pointerdown" | "pointerup" | "pointercancel"),
        );
    }
}

async fn probe(window: web_sys::Window, choices: Rc<RefCell<Vec<Candidate>>>, tx: std::sync::mpsc::Sender<Reply>, ctx: egui::Context) {
    let matcher = Rc::new(RefCell::new(TapMatcher::default()));
    let active = Rc::new(Cell::new(true));
    let refused = Rc::new(Cell::new(false));
    let opening = Rc::new(Cell::new(choices.borrow().len()));
    let devices: Vec<_> = choices.borrow().iter().map(|c| (c.device.clone(), c.signals.clone())).collect();
    let owned = Rc::new((0..devices.len()).map(|_| Cell::new(false)).collect::<Vec<_>>());
    let mut listeners = Vec::new();
    for (name, down) in [("pointerdown", Some(true)), ("pointerup", Some(false)), ("pointercancel", None)] {
        let matcher = matcher.clone();
        let window_for_event = window.clone();
        if let Some(listener) = Listener::new(window.clone().into(), name, move |event| {
            if let Some(pointer) = event.dyn_ref::<web_sys::PointerEvent>().filter(|p| p.is_trusted() && p.pointer_type() == "pen") {
                matcher.borrow_mut().pointer(now(&window_for_event), pointer.pointer_id(), down);
                // The identification tap must not also draw or click a control.
                event.prevent_default();
                event.stop_propagation();
            }
        }) {
            listeners.push(listener);
        }
    }
    for name in ["pagehide", "visibilitychange"] {
        let active = active.clone();
        let window = window.clone();
        let devices = devices.clone();
        let owned = owned.clone();
        let target: web_sys::EventTarget = if name == "visibilitychange" {
            match window.document() {
                Some(document) => document.into(),
                None => continue,
            }
        } else {
            window.clone().into()
        };
        if let Some(listener) = Listener::new(target, name, move |_| {
            if name == "pagehide" || window.document().is_none_or(|d| d.hidden()) {
                active.set(false);
                for (index, (device, _)) in devices.iter().enumerate() {
                    if owned.get(index).is_some_and(Cell::get) && get(device, "opened").ok().and_then(|v| v.as_bool()) == Some(true) {
                        if let Ok(promise) = call(device, "close") {
                            wasm_bindgen_futures::spawn_local(async move {
                                let _ = JsFuture::from(promise).await;
                            });
                        }
                    }
                }
            }
        }) {
            listeners.push(listener);
        }
    }
    for (index, (device, signals)) in devices.iter().cloned().enumerate() {
        let report_matcher = matcher.clone();
        let report_owned = owned.clone();
        let window_for_event = window.clone();
        if let Ok(target) = device.clone().dyn_into::<web_sys::EventTarget>()
            && let Some(listener) = Listener::new(target, "inputreport", move |event| {
                if !report_owned.get(index).is_some_and(Cell::get) {
                    return;
                }
                let value: &JsValue = event.as_ref();
                let Some(report_id) = get(value, "reportId").ok().and_then(|v| v.as_f64()).filter(|v| (0.0..=255.0).contains(v)) else {
                    return;
                };
                let Ok(data) = get(value, "data").and_then(|v| v.dyn_into::<js_sys::DataView>()) else {
                    return;
                };
                if data.byte_length() > 65_536 {
                    return;
                }
                let bytes: Vec<u8> = (0..data.byte_length()).map(|i| data.get_uint8(i)).collect();
                report_matcher.borrow_mut().report(index, now(&window_for_event), &signals, report_id as u8, &bytes);
            })
        {
            listeners.push(listener);
        }
        let active = active.clone();
        let refused = refused.clone();
        let opening = opening.clone();
        let owned = owned.clone();
        let matcher = matcher.clone();
        wasm_bindgen_futures::spawn_local(async move {
            let result = match call(&device, "open") {
                Ok(promise) => JsFuture::from(promise).await,
                Err(error) => Err(error),
            };
            if result.is_err() {
                refused.set(true);
            } else if let Some(owned) = owned.get(index) {
                owned.set(true);
            }
            // Only taps observed after every candidate finishes opening can prove uniqueness.
            matcher.borrow_mut().candidate_opened();
            opening.set(opening.get().saturating_sub(1));
            // An open may finish after timeout or page hiding. Close late successes too.
            if !active.get()
                && result.is_ok()
                && let Ok(promise) = call(&device, "close")
            {
                let _ = JsFuture::from(promise).await;
            }
        });
    }
    let _ = tx.send(Reply::TapWaiting);
    ctx.request_repaint();
    let start = now(&window);
    let mut winner = None;
    for _ in 0..240 {
        delay(&window, 50).await;
        if !active.get() || window.document().is_none_or(|d| d.hidden()) {
            break;
        }
        // Wait for every open to settle before trusting uniqueness.
        if opening.get() == 0 {
            let matcher = matcher.borrow();
            winner = matcher
                .pointers
                .last()
                .filter(|(time, _, down)| *down == Some(false) && now(&window) - time >= 120.0)
                .and_then(|_| matcher.winner(devices.len()));
            if winner.is_some() || refused.get() && owned.iter().all(|opened| !opened.get()) {
                break;
            }
        }
        if now(&window) - start >= 12_000.0 {
            break;
        }
    }
    active.set(false);
    drop(listeners);
    // Start every close before awaiting any one device's response.
    let closing: Vec<_> = devices
        .iter()
        .enumerate()
        .filter_map(|(index, (device, _))| {
            (owned.get(index).is_some_and(Cell::get) && get(device, "opened").ok().and_then(|v| v.as_bool()) == Some(true))
                .then(|| call(device, "close").ok())
                .flatten()
        })
        .collect();
    for promise in closing {
        let _ = JsFuture::from(promise).await;
    }
    let choices = choices.borrow();
    if let Some(candidate) = winner.and_then(|i| choices.get(i)) {
        remember(&window, candidate);
    }
    let _ = tx.send(tap_result(choices.iter().map(|c| c.caps).collect(), winner, refused.get()));
    ctx.request_repaint();
}

pub fn install(app: &mut solidcraft_ui_egui::SolveApp, window: &web_sys::Window, ctx: &egui::Context) {
    let Ok(hid) = get(window.navigator().as_ref(), "hid") else {
        return;
    };
    let Ok(request) = get(&hid, "requestDevice").and_then(|v| v.dyn_into::<Function>()) else {
        return;
    };
    let choices = Rc::new(RefCell::new(Vec::<Candidate>::new()));
    let page_only = Rc::new(Cell::new(false));
    for tap in [false, true] {
        let (window, ctx, hid, request, choices, page_only) =
            (window.clone(), ctx.clone(), hid.clone(), request.clone(), choices.clone(), page_only.clone());
        let callback = Box::new(move || {
            let (tx, rx) = std::sync::mpsc::channel();
            // requestDevice must run synchronously inside this button's user activation.
            let reuse = tap && !choices.borrow().is_empty();
            let promise = if reuse {
                call(&hid, "getDevices")
            } else {
                js_sys::JSON::parse(&chooser_options(!tap || page_only.get()).to_string())
                    .and_then(|options| request.call1(&hid, &options))
                    .and_then(|v| v.dyn_into::<Promise>())
            };
            let (window, ctx, choices, page_only) = (window.clone(), ctx.clone(), choices.clone(), page_only.clone());
            wasm_bindgen_futures::spawn_local(async move {
                let result = match promise {
                    Ok(promise) => JsFuture::from(promise).await,
                    Err(error) => Err(error),
                };
                match result {
                    Ok(devices) => {
                        if Array::from(&devices).length() == 0 {
                            if reuse {
                                choices.borrow_mut().clear();
                            }
                            let _ = tx.send(Reply::Cancelled);
                            ctx.request_repaint();
                            return;
                        }
                        *choices.borrow_mut() = candidates(devices);
                        if choices.borrow().is_empty() {
                            let _ = tx.send(Reply::Unavailable);
                        } else if tap {
                            probe(window, choices, tx, ctx).await;
                            return;
                        } else {
                            let choices = choices.borrow();
                            if let [candidate] = choices.as_slice() {
                                remember(&window, candidate);
                            }
                            let caps = combined_capabilities(choices.iter().map(|c| c.caps));
                            let _ = tx.send(Reply::Found(caps));
                        }
                    }
                    Err(error) => {
                        // Current Chrome supports both fields on both desktop OSes. If a
                        // browser rejects the usage filter, retry page-only on the next
                        // click, keeping user activation and respecting chooser cancellation.
                        if get(&error, "name").ok().and_then(|v| v.as_string()).as_deref() == Some("TypeError") && tap && !page_only.get() {
                            page_only.set(true);
                            let _ = tx.send(Reply::PageFallback);
                        } else {
                            let _ = tx.send(Reply::Unavailable);
                        }
                    }
                }
                ctx.request_repaint();
            });
            rx
        });
        if tap {
            app.pen_detector.tap_request = Some(callback);
        } else {
            app.pen_detector.request = Some(callback);
        }
    }
    let window_for_choice = window.clone();
    let chosen = choices.clone();
    app.pen_detector.choose = Some(Box::new(move |index| {
        let choices = chosen.borrow();
        let candidate = choices.get(index)?;
        remember(&window_for_choice, candidate);
        Some(candidate.caps)
    }));
    // getDevices never opens a chooser or a HID connection. Permission revocation,
    // disconnection and ambiguous identical descriptors cannot silently restore a pen.
    let (tx, rx) = std::sync::mpsc::channel();
    app.pen_detector.restore(rx);
    let (window, ctx) = (window.clone(), ctx.clone());
    wasm_bindgen_futures::spawn_local(async move {
        let saved = window.local_storage().ok().flatten().and_then(|s| s.get_item(STORAGE).ok().flatten());
        if let Ok(promise) = call(&hid, "getDevices")
            && let Ok(devices) = JsFuture::from(promise).await
        {
            *choices.borrow_mut() = candidates(devices);
            if let Some(saved) = saved {
                let descriptors: Vec<_> = choices.borrow().iter().map(|c| c.descriptor.clone()).collect();
                if let Some(index) = remembered_index(&saved, &descriptors)
                    && let Some(candidate) = choices.borrow().get(index)
                {
                    let _ = tx.send(Reply::Restored(candidate.caps));
                    ctx.request_repaint();
                    return;
                }
            }
        }
        // No saved choice is normal startup, not a failed detection.
        let _ = tx.send(Reply::Ready);
        ctx.request_repaint();
    });
}
