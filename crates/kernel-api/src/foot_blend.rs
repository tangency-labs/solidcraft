//! The foot blend as a body ([`FootBlends`]): a blend along one edge set by its two legs, as a
//! leg gauge measures them (straight from the edge to each toe, in the plane square to the
//! edge), not by a rolling ball. It is built as a solid of its own beside the body, which is
//! only read; the application decides what to do with it (unite it, show it, measure it). A
//! weld bead is one use; a sealant or glue bead is another.

use crate::{Backend, Vec3};

/// A kernel's foot blend.
pub trait FootBlends: Backend {
    /// The foot blend along the edge of `body` nearest `edge`, as a closed solid of its own: on
    /// each of the edge's two faces a foot at that face's leg from the edge (`legs`, the first on
    /// the face the kernel reads first at the edge); between the feet the chord or, for a
    /// sagitta that is not zero, the arc that far off it at its middle (positive: rising out of
    /// the corner); square ends. An error for a leg that is not a positive number, a sagitta
    /// that is no number, an edge not between two faces meeting in an inside corner, or legs
    /// that do not build there.
    fn foot_blend_body(&self, body: &Self::Form, edge: Vec3, legs: [f64; 2], sagitta: f64) -> Result<Self::Form, Self::Error>;
}
