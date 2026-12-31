//! The degrees of freedom the open sketch shows: in the sketch panel, the status bar and the
//! Sketch Report. The panel's "Ignore loose construction" (#28954) leaves out
//! those that move construction geometry only.

use std::cell::RefCell;
use std::sync::{Arc, Weak};

use solidcraft_engine::doc::{ModelState, SolvedSketch};
use solidcraft_engine::sketch::{ConstructionParts, drawing_dof};

use crate::SolveApp;

thread_local! {
    /// The sketches counted last, the newest at the end, and their freedoms: the panel, the status
    /// bar and an open Sketch Report, which can be of another sketch, ask every frame, and a count
    /// takes a solve. A solved sketch is never changed in place, and the weak pointer keeps its
    /// address from being used again.
    static COUNTED: RefCell<Vec<(Weak<SolvedSketch>, usize)>> = const { RefCell::new(Vec::new()) };
}
/// How many counts are kept: the open sketch's, the report's, and room for one more of each.
const KEPT: usize = 4;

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
    let known = COUNTED.with(|c| c.borrow().iter().find(|(w, _)| std::ptr::eq(w.as_ptr(), Arc::as_ptr(ss))).map(|(_, dof)| *dof));
    Some(known.unwrap_or_else(|| {
        let dof = drawing_dof(&ss.sketch, &ss.report);
        COUNTED.with(|c| {
            let mut counted = c.borrow_mut();
            counted.retain(|(w, _)| w.strong_count() > 0);
            let over = (counted.len() + 1).saturating_sub(KEPT);
            counted.drain(..over);
            counted.push((Arc::downgrade(ss), dof));
        });
        dof
    }))
}

/// The construction geometry left out of the count: none while the option is off.
pub(crate) fn left_out(app: &SolveApp, sketch: &solidcraft_engine::sketch::Sketch) -> ConstructionParts {
    if without_construction(app) { sketch.construction_parts() } else { ConstructionParts::default() }
}

/// The freedoms kept, for a test that nothing is counted twice.
#[cfg(test)]
fn counted() -> usize {
    COUNTED.with(|c| c.borrow().len())
}

#[cfg(test)]
#[path = "sketch_freedom_tests.rs"]
mod tests;
