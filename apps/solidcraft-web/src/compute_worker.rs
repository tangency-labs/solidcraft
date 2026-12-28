//! The Forms compute worker: the app's own wasm, run in a dedicated worker.
//!
//! `compute-worker.js` loads the page's wasm-bindgen script and instantiates the page's compiled
//! wasm in a worker (`form_check_worker.rs` starts it), so the browser downloads and compiles the
//! app once. Its `main` comes here first: in a worker this answers the page's Form CAD checks,
//! combined previews and transforms, and never builds the UI or asks for a GPU.

use solidcraft_engine::forms_prototype::BrowserTransform;
use solidcraft_engine::forms_prototype::validation::BrowserCheck;
use solidcraft_ui_egui::forms_prototype::BrowserPreview;
use solidcraft_ui_egui::preview::BrowserGearPreview;
use solidcraft_web::{Kind, frame, frame_bytes, read};
use wasm_bindgen::{JsCast, closure::Closure};
use web_sys::{DedicatedWorkerGlobalScope, MessageEvent};

/// Run as the compute worker when this wasm was started in a dedicated worker; false in a page.
pub(crate) fn start() -> bool {
    let Ok(scope) = js_sys::global().dyn_into::<DedicatedWorkerGlobalScope>() else { return false };
    // History commands evaluated ahead of the page keep one session here from request to request
    // (`ahead_worker.rs` gives them a worker of their own).
    let mut mirror = solidcraft_engine::browser_ahead::Mirror::default();
    let reply = scope.clone();
    let receive = Closure::<dyn FnMut(MessageEvent)>::new(move |event: MessageEvent| {
        let handled = (|| -> Result<Vec<u8>, String> {
            let bytes = frame_bytes(event.data()).map_err(str::to_owned)?;
            let (kind, id, input) = read(&bytes).map_err(str::to_owned)?;
            let (kind, response) = match kind {
                Kind::Mesh => (Kind::Meshed, solidcraft_web::mesh_wire::generate(input).ok_or("invalid mesh batch")?),
                Kind::Check => (Kind::Checked, BrowserCheck::run(input).map_err(|error| error.to_string())?),
                Kind::Preview => (Kind::Previewed, BrowserPreview::run(input)?),
                Kind::Transform => (Kind::Transformed, BrowserTransform::run(input).map_err(|error| error.to_string())?),
                Kind::Motion => (Kind::Simulated, solidcraft_ui_egui::dialogs_motion::BrowserMotion::run(input)?),
                Kind::Gear => (Kind::GearPreviewed, BrowserGearPreview::run(input)?),
                Kind::Ahead => (Kind::Aheaded, mirror.answer(input).map_err(|error| error.to_string())?),
                _ => return Err("unexpected Form CAD worker request".into()),
            };
            frame(kind, id, &response).map_err(str::to_owned)
        })();
        let output = handled.or_else(|_| frame(Kind::Failed, 0, &[]));
        if let Ok(bytes) = output
            && reply.post_message(&js_sys::Uint8Array::from(bytes.as_slice())).is_ok()
        {
            return;
        }
        reply.close();
    })
    .into_js_value();
    scope.set_onmessage(Some(receive.unchecked_ref()));
    if let Ok(ready) = frame(Kind::Ready, 0, &[])
        && scope.post_message(&js_sys::Uint8Array::from(ready.as_slice())).is_ok()
    {
        return true;
    }
    scope.close();
    true
}
