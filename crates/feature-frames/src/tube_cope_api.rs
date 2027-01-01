//! Round-tube copes: a tube's straight end cut to fit the outside cylinders of
//! mating tubes, and the cut unwrapped as a 1:1 template. The values are the record's
//! (`crate::tube_cope_data`); the refusals are the kernel's, as data.

/// Why a mate cannot cope a tube's end.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CopeRefusal {
    /// The mate's axis passes this far (mm) from the endpoint.
    OffAxis {
        /// The distance from the endpoint to the mate's axis (mm).
        distance: f64,
    },
    /// The mate is smaller than the tube.
    Smaller {
        /// The mate's outside diameter (mm).
        mate_diameter: f64,
        /// The tube's outside diameter (mm).
        tube_diameter: f64,
    },
    /// The mate runs almost parallel to the tube.
    Parallel {
        /// The joint's sine.
        sine: f64,
    },
    /// The cut may reach the tube's other end or its next bend.
    PastTerminal,
    /// The cut may meet one of the mate's end caps.
    MateEnd,
    /// The joint reaches one of the mate's own copes.
    MateCope,
    /// The mate's cylinder may also meet a bend or another portion of the tube.
    MeetsOther,
}

/// Why a cope cannot be unwrapped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TemplateRefusal {
    /// The sampling bound needs more than the allowed segments.
    TooManySegments,
    /// A station left the cut's retained depth: the record does not describe this cut.
    OutsideDepth,
    /// The caller stopped it.
    Cancelled,
}

/// An end, mate, radius, seam or tolerance the kernel refuses as out of range, in its words.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct CopeFailed(pub String);
