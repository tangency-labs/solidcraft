//! Floating welds (T79) on the model: their sketch path read from a state, which the weld crate
//! does not see, and handed to its builder.
use solidcraft_kernel::PathSeg;

use crate::ModelState;
use crate::weld::WeldSettings;
use crate::weld_build::{BuiltWeld, WeldBuildRefusal};
use crate::weld_symbol_place::Tie;

/// A floating weld's path on `state`: its sketch curves chained, and the sketch's normal, the
/// weld's up (Q19). `None` for a weld picked on parts.
pub fn float_path(s: &WeldSettings, state: &ModelState) -> Option<Result<(Vec<PathSeg>, [f64; 3]), WeldBuildRefusal>> {
    let path = s.path.as_ref()?;
    Some(
        crate::eval::weld_path(state, path.sketch, &path.curves)
            .map(|(segs, up)| (segs, [up.x, up.y, up.z]))
            .map_err(|e| WeldBuildRefusal::Path(e.to_string())),
    )
}

/// Whether the floating weld `s` has the same path on `was` as on `now`, so beads built on `was`
/// still hold: its parts are none, so a sketch edit changes only this. True for a weld picked on
/// parts.
pub fn same_float_path(s: &WeldSettings, was: &ModelState, now: &ModelState) -> bool {
    s.path.is_none() || float_path(s, was).map(Result::ok) == float_path(s, now).map(Result::ok)
}

/// Builds the floating weld `s` along its sketch path on `state`
/// ([`crate::weld_build::build_floating`]).
///
/// # Errors
/// [`WeldBuildRefusal::Picks`] for a weld with no path, [`WeldBuildRefusal::Path`] for a path not
/// in the model, and the builder's.
pub fn build_floating(s: &WeldSettings, state: &ModelState) -> Result<BuiltWeld, WeldBuildRefusal> {
    let (path, up) = float_path(s, state).ok_or(WeldBuildRefusal::Picks("a floating weld needs a path"))??;
    crate::weld_build::build_floating(s, path, up)
}

/// Where a floating weld's symbol is drawn on `state` ([`crate::weld_symbol_place::float_tie`]).
/// None for a weld picked on parts, or a path that is not there.
pub fn float_tie(settings: &WeldSettings, state: &ModelState) -> Option<Tie> {
    let (path, up) = float_path(settings, state)?.ok()?;
    crate::weld_symbol_place::float_tie(settings, &path, up)
}
