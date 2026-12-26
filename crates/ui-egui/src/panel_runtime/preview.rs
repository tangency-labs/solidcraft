//! The display cache belongs to one active gesture. Nothing in this module opens
//! a document, changes the design, or participates in picking or command dispatch.
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

#[path = "preview_mesh.rs"]
mod mesh;
#[path = "preview_source.rs"]
mod source;

use crate::gpu::MovingLayer;
use mesh::PreviewMesh;
use source::PreviewSource;

#[derive(Default)]
pub(super) struct DragPreview(OnceLock<Option<Loading>>);

struct Loading {
    source: PreviewSource,
    mesh: Arc<OnceLock<Option<PreviewMesh>>>,
}

// Bound concurrent file work even when a slow read outlives a cancelled drag.
struct Reader(&'static AtomicBool);
static READING: AtomicBool = AtomicBool::new(false);

impl Drop for Reader {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

// Reserve the worker before initializing the gesture. A busy worker is a transient
// condition, whereas a refused source or failed spawn is final for this gesture.
fn start_read<'a, T>(
    reading: &'static AtomicBool,
    cache: &'a OnceLock<Option<T>>,
    ctx: &egui::Context,
    start: impl FnOnce(Reader) -> Option<T>,
) -> Option<&'a T> {
    if let Some(cached) = cache.get() {
        return cached.as_ref();
    }
    if reading.swap(true, Ordering::AcqRel) {
        ctx.request_repaint_after(Duration::from_millis(50));
        return None;
    }
    let reader = Reader(reading);
    cache.get_or_init(|| start(reader)).as_ref()
}

impl DragPreview {
    pub(super) fn at(
        &self,
        app: &crate::SolveApp,
        ctx: &egui::Context,
        panel: &solidcraft_engine::plugin::PanelSnapshot,
        reference: &str,
        point_mm: [f64; 3],
    ) -> Option<MovingLayer> {
        if reference.is_empty() || app.viewport.gpu.is_none() {
            return None;
        }
        let loading = start_read(&READING, &self.0, ctx, |reader| {
            let source = PreviewSource::approved(&app.session, &panel.plugin, &panel.approval, reference)?;
            let mesh = Arc::new(OnceLock::new());
            let result = Arc::downgrade(&mesh);
            let input = source.clone();
            let accent = crate::workspace::tab_accent(&solidcraft_theme::Tokens::get(), "MODEL").color;
            let ctx = ctx.clone();
            std::thread::Builder::new()
                .name("panel drag preview".into())
                .spawn(move || {
                    let _reader = reader;
                    let geometry = input.load();
                    if let Some(result) = result.upgrade() {
                        let _ = result.set(geometry.and_then(|data| mesh::build(data, accent)));
                        ctx.request_repaint();
                    }
                })
                .ok()?;
            Some(Loading { source, mesh })
        })?;
        let ready = loading.mesh.get()?.as_ref()?;
        if !loading.source.current(&app.session) {
            return None;
        }
        Some(ready.layer(point_mm, ctx.cumulative_frame_nr(), app.viewport.tile))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plugin_drag_preview_retries_a_busy_reader_during_the_same_gesture() {
        static BUSY: AtomicBool = AtomicBool::new(false);
        let ctx = egui::Context::default();
        let previous = OnceLock::new();
        let held = OnceLock::new();
        // Keep the first worker's reservation alive after the pointer has moved on.
        assert!(start_read(&BUSY, &previous, &ctx, Some).is_some());
        assert!(start_read(&BUSY, &held, &ctx, |_| Some(1)).is_none());
        assert!(held.get().is_none());
        drop(previous);
        assert_eq!(start_read(&BUSY, &held, &ctx, |_| Some(2)), Some(&2));
        assert_eq!(start_read(&BUSY, &held, &ctx, |_| Some(3)), Some(&2));
        assert!(!BUSY.load(Ordering::Acquire));
    }
}
