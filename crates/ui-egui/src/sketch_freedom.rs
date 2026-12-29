//! The degrees of freedom the open sketch shows: in the sketch panel, the status bar and the
//! Sketch Report. The panel's "Ignore loose construction" (#28954) leaves out
//! those that move construction geometry only.

use std::cell::RefCell;
use std::sync::{Arc, Weak};

use solidcraft_engine::doc::{ModelState, SolvedSketch};
use solidcraft_engine::sketch::{ConstructionParts, drawing_dof};

use crate::SolveApp;

thread_local! {
    /// The last sketch counted and its freedoms: the panel and the status bar ask every frame, and
    /// a count takes a solve. A solved sketch is never changed in place, and the weak pointer
    /// keeps its address from being used again.
    static LAST: RefCell<Option<(Weak<SolvedSketch>, usize)>> = const { RefCell::new(None) };
}

/// Whether construction geometry is left out.
pub(crate) fn without_construction(app: &SolveApp) -> bool {
    app.preferences.sketch_dof_without_construction
}

/// The freedoms to show for sketch `id` of `world`; none when the world has no such sketch.
pub(crate) fn shown(app: &SolveApp, world: &ModelState, id: u64) -> Option<usize> {
    let ss = world.sketches.iter().find(|s| s.feature == id)?;
    if !without_construction(app) {
        return Some(ss.report.shown_dof());
    }
    let known = LAST.with(|l| l.borrow().as_ref().filter(|(w, _)| std::ptr::eq(w.as_ptr(), Arc::as_ptr(ss))).map(|(_, dof)| *dof));
    Some(known.unwrap_or_else(|| {
        let dof = drawing_dof(&ss.sketch, &ss.report);
        LAST.with(|l| *l.borrow_mut() = Some((Arc::downgrade(ss), dof)));
        dof
    }))
}

/// The construction geometry left out of the count: none while the option is off.
pub(crate) fn left_out(app: &SolveApp, sketch: &solidcraft_engine::sketch::Sketch) -> ConstructionParts {
    if without_construction(app) { sketch.construction_parts() } else { ConstructionParts::default() }
}

#[cfg(test)]
#[path = "sketch_freedom_tests.rs"]
mod tests;
