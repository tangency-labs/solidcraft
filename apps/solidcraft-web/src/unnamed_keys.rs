//! Key events without a `key` or a `code` never reach eframe (#24020).
//!
//! On an iPad, Apple Pencil handwriting (Scribble) sends some key events with neither field set.
//! eframe 0.37 reads both through web-sys, whose getters throw when the value isn't a string, and
//! the throw comes inside its keydown listener while that listener holds the runner. The runner
//! stays locked, every later event is dropped, and the app stops answering until a reload.
//!
//! So a capture listener on the window, which runs before eframe's listeners on the canvas and on
//! its hidden text input, stops such an event there. The handwritten text still arrives through
//! the `input` event, which this leaves alone. (A shim here, not a patch to eframe.)

pub use web::install;

mod web {
    use wasm_bindgen::JsCast;
    use wasm_bindgen::closure::Closure;

    /// Stop every `keydown` and `keyup` without a readable `key` and `code` before eframe sees it.
    pub fn install(window: &web_sys::Window) {
        let on = Closure::<dyn FnMut(web_sys::Event)>::new(move |e: web_sys::Event| {
            let is_string = |field: &str| js_sys::Reflect::get(e.as_ref(), &field.into()).is_ok_and(|v| v.is_string());
            if !(is_string("key") && is_string("code")) {
                e.stop_immediate_propagation();
            }
        });
        let options = web_sys::AddEventListenerOptions::new();
        options.set_capture(true);
        for kind in ["keydown", "keyup"] {
            let _ = window.add_event_listener_with_callback_and_add_event_listener_options(kind, on.as_ref().unchecked_ref(), &options);
        }
        // The listener lives as long as the page.
        on.forget();
    }
}
