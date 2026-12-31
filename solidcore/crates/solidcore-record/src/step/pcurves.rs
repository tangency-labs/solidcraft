//! Which edges of a written STEP file carry parameter-space curves (`PCURVE`): the edge's curve
//! again, in the (u, v) of each face beside it. The 3D curve is the edge either way, and is what
//! every file prefers (`CURVE_3D`), so a file with fewer holds the same model in less text.
//!
//! Origin: new in solidcore, with no SolidCraft or SMLib counterpart.
//!
//! Deviations: none.

/// The parameter-space curves a STEP file is written with.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum WrittenPcurves {
    /// Those of every edge on every face whose parameters STEP shares. What a file is written with
    /// unless asked otherwise.
    #[default]
    All,
    /// Only those a reader could not work out in one way: none for an edge on a plane, nor for a
    /// line or circle on a cylinder or cone, unless it is the face's seam.
    Needed,
    /// None: every edge is its 3D curve alone.
    None,
}
