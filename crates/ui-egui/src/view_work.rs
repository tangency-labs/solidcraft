//! What the view has made and what it has kept since the window opened, counted (`ui.inspect`,
//! `view_work`): so that a filter, a hidden part or a camera move can be seen to leave alone what
//! it does not change, on any machine and without a clock.

use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::{Value, json};

use crate::SolveApp;

/// The counts, each only ever growing. What makes a scene only borrows the app, hence the atomics.
#[derive(Default)]
pub(crate) struct ViewWork {
    /// Model scenes left as they were although the design changed: the change is one of what is
    /// written on the model.
    pub(crate) scenes_kept: AtomicU64,
    /// Bodies whose own triangles and lines were written into a block of the model scene, and
    /// those whose block was taken over from the scene before.
    pub(crate) bodies_built: AtomicU64,
    pub(crate) bodies_kept: AtomicU64,
    /// Parts drawn at each place they stand whose shared triangles were packed for the scene, and
    /// those whose triangles were at hand.
    pub(crate) parts_built: AtomicU64,
    pub(crate) parts_kept: AtomicU64,
    /// Annotations (frames, datums, dimensions) found on the model again, and those kept when
    /// the design changed elsewhere.
    pub(crate) annotations_found: AtomicU64,
    pub(crate) annotations_kept: AtomicU64,
    /// Finished pictures of files thrown away: the file was saved or opened anew meanwhile.
    pub(crate) late_pictures: AtomicU64,
}

/// Add `n` to a count.
pub(crate) fn add(count: &AtomicU64, n: usize) {
    count.fetch_add(n as u64, Ordering::Relaxed);
}

impl ViewWork {
    /// Every count by its name in `ui.inspect`.
    pub(crate) fn counts(&self) -> [(&'static str, u64); 8] {
        [
            ("scenes_kept", &self.scenes_kept),
            ("bodies_built", &self.bodies_built),
            ("bodies_kept", &self.bodies_kept),
            ("parts_built", &self.parts_built),
            ("parts_kept", &self.parts_kept),
            ("annotations_found", &self.annotations_found),
            ("annotations_kept", &self.annotations_kept),
            ("late_pictures", &self.late_pictures),
        ]
        .map(|(name, count)| (name, count.load(Ordering::Relaxed)))
    }
}

/// `ui.inspect`'s `view_work`: the counts, the model scenes built, and the features the model of the
/// design in front has evaluated. That one is the model's own and not the window's: it is another in
/// another tab, and starts again when the design is computed from nothing.
pub(crate) fn inspect(app: &SolveApp) -> Value {
    let mut out: serde_json::Map<String, Value> =
        app.viewport.work.counts().into_iter().map(|(name, count)| (name.to_owned(), json!(count))).collect();
    out.insert("scenes_built".into(), json!(app.viewport.scenes_built));
    out.insert("features_evaluated".into(), json!(app.session.model.recomputed));
    Value::Object(out)
}
