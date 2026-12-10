//! What an engagement-driven clearing is cut with, and every check on it.
//!
//! Every field is hostile input: the engaged-arc limit is a promise the generated path is judged
//! against, so a limit outside `(0, 2π]`, a length that is not a finite number above 0, a
//! tolerance wider than [`MAX_CHORD_TOLERANCE`] or a step budget above the fixed cap is a typed
//! error, never a silent clamp.

use std::f64::consts::{FRAC_PI_2, TAU};

use serde::{Deserialize, Serialize};

use crate::ops::{Cut, Heights};
use crate::tool::Tool;
use crate::{Result, invalid};

/// Most passes one plan may generate. A plan that needs more is refused rather than truncated.
pub const MAX_STEPS: usize = 20_000;
/// Largest chord tolerance accepted (mm). A chord error above this is a different shape, not a
/// tolerance.
pub const MAX_CHORD_TOLERANCE: f64 = 1.0;
/// Largest allowance accepted (mm).
pub const MAX_ALLOWANCE: f64 = 1.0e6;

/// What an engagement-driven clearing is cut with.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct AdaptiveParams {
    /// Heights, feeds and the stepdown, as every operation has them.
    pub cut: Cut,
    /// The engaged arc above which a cutting move is over the limit (radians, above 0 and at most
    /// 2π). The advance into material is derived from it, and every emitted cut is measured
    /// against it.
    pub max_arc: f64,
    /// Steepest descent used to enter material nothing has cleared (radians, 0 to π/2). Zero
    /// plunges where the measured plunge is under the limit; where it is not, a shallow default
    /// stands in rather than a plunge silently over the limit.
    pub ramp_angle: f64,
    /// Material left on the walls (mm, 0 or more). It stays as rest, never cut.
    pub wall_allowance: f64,
    /// Material left on the floor (mm, 0 or more): the deepest level stops this far above the
    /// operation's bottom.
    pub floor_allowance: f64,
    /// Shortest useful cut (mm, above 0): a remaining component narrower than this is rest, and a
    /// pass that would advance less is not taken.
    pub min_cut: f64,
    /// Chord error allowed on curved boundaries (mm, above 0 and at most
    /// [`MAX_CHORD_TOLERANCE`]). It bounds how long a cut along a curve may be, and it never
    /// widens the arc limit: a limit comparison gets [`crate::limited::ANGLE_SLACK`] of room in
    /// radians, not this.
    pub tolerance: f64,
    /// Climb milling: the material on the left of the tool's travel.
    pub climb: bool,
    /// Hard bound on generated passes (1 to [`MAX_STEPS`]).
    pub max_steps: usize,
    /// Most feed any move may run at (mm/min, above 0 and at most 1e6).
    pub max_feed: f64,
}

impl AdaptiveParams {
    /// Checks every field. `tool` is validated too: its diameter must be above 0.
    pub(crate) fn validate(&self, tool: &Tool) -> Result<()> {
        tool.validate()?;
        self.cut.validate()?;
        if !(self.max_arc > 0.0) || self.max_arc > TAU || !self.max_arc.is_finite() {
            return invalid("the engaged-arc limit must be above 0 and at most 2π");
        }
        if !(self.ramp_angle >= 0.0) || self.ramp_angle > FRAC_PI_2 || !self.ramp_angle.is_finite() {
            return invalid("the ramp angle must be between 0 and 90 degrees");
        }
        for (what, v) in [("wall allowance", self.wall_allowance), ("floor allowance", self.floor_allowance)] {
            if !(v >= 0.0) || !v.is_finite() || v > MAX_ALLOWANCE {
                return invalid(format!("the {what} must be 0 or more and finite"));
            }
        }
        if !(self.min_cut > 0.0) || !self.min_cut.is_finite() || self.min_cut > MAX_ALLOWANCE {
            return invalid("the shortest useful cut must be above 0 and finite");
        }
        if !(self.tolerance > 0.0) || !self.tolerance.is_finite() || self.tolerance > MAX_CHORD_TOLERANCE {
            return invalid(format!("the tolerance must be above 0 and at most {MAX_CHORD_TOLERANCE} mm"));
        }
        if self.max_steps == 0 || self.max_steps > MAX_STEPS {
            return invalid(format!("the step budget must be from 1 to {MAX_STEPS}"));
        }
        if !(self.max_feed > 0.0) || self.max_feed > 1.0e6 || !self.max_feed.is_finite() {
            return invalid("the maximum feed must be above 0 and at most 1e6 mm/min");
        }
        if !(tool.diameter > 0.0) {
            return invalid("the tool diameter must be above 0");
        }
        Ok(())
    }
}

/// The depth levels of the operation, raised by the floor allowance: top to bottom, evenly
/// spaced and at most a stepdown apart, the last at `bottom + floor_allowance`.
pub(crate) fn levels(params: &AdaptiveParams) -> Result<Vec<f64>> {
    let heights = Heights { bottom: params.cut.heights.bottom + params.floor_allowance, ..params.cut.heights };
    if !(heights.top > heights.bottom) {
        return invalid("the floor allowance leaves no depth to cut");
    }
    Cut { heights, ..params.cut }.levels()
}
