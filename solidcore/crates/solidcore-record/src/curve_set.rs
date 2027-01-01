//! Curves an export writes beside the bodies of a part: a sketch's curves, as one named set.
//!
//! Plain data, like the rest of the record: the curves are the record's own ([`Curve`]) with the
//! interval of its parameter each is drawn over. What a file writes them as is the writer's
//! (`solidcore_step::write::curves`).
//!
//! Origin: new in solidcore, with no SMLib counterpart.
//!
//! Deviations: none.

use crate::brep::Curve;

/// One curve of a [`CurveSet`], in mm in the frame of the part it is written with.
#[derive(Clone, Debug, PartialEq)]
pub struct SetCurve {
    /// Its name in the file: its id in the sketch, so a reader can match it to the curve it was.
    pub name: String,
    /// The curve.
    pub curve: Curve,
    /// The part of its parameter that is drawn, from its start to its end.
    pub interval: [f64; 2],
}

/// A named set of curves: one sketch's.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CurveSet {
    /// The set's name in the file: the sketch's.
    pub name: String,
    /// Its curves, in the sketch's order.
    pub curves: Vec<SetCurve>,
}
