//! Print bridges as data: a place on a body where a one-layer floor lets a slicer bridge a hole
//! that would print unsupported ([`Finding`]). Plain data: the search is the kernel's, through
//! solidcore-ops' `print_bridges`.
use serde::{Deserialize, Serialize};

use crate::profile::Region2;
use crate::Plane;

/// What kind of overhang a finding is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// A downward planar step with a smaller hole continuing upward from it (a counterbore
    /// printed upside down, a hole opening onto a ledge above).
    Step,
    /// The round roof of a horizontal hole.
    Roof,
}

/// One place that wants a floor.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Finding {
    /// What it is.
    pub kind: Kind,
    /// The face that names it, by its index in the body's record: the step's planar face, or
    /// the roof's hole wall.
    pub face: usize,
    /// The hole wall, by its index: the narrow hole's wall above a step, or the roof's wall.
    pub wall: usize,
    /// Where the floor starts: its normal is the print direction, and the floor is one layer
    /// extruded along it.
    pub plane: Plane,
    /// The floor's outline in `plane`: the narrow hole's circle, or the strip across the hole.
    pub profile: Region2,
    /// A step's disc radius, or the roof hole's radius, in mm.
    pub radius: f64,
    /// The thickest layer a roof's strip can have inside the hole, in mm; `None` for a step.
    pub room: Option<f64>,
}
