//! A dome's shape and why a dome is refused (solidcore's `error::dome`, re-exported there), and
//! the refusals' words.

/// The shape of a dome on a circular or outlined face: the input an application names with its
/// refusals, so a build without a kernel has it too.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DomeShape {
    /// The quarter-ellipse meridian: on a circle, the half ellipsoid of revolution.
    Elliptical,
    /// The sphere through the rim and the apex, on a circle: a spherical cap.
    Spherical,
}

/// Why a dome is refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum DomeRefusal {
    /// The face is not planar.
    #[error("the face is not planar")]
    NotPlanar,
    /// The face has holes and is no ring between two circles about one centre.
    #[error(
        "the face has holes, and a dome takes one outline or a ring between two concentric circles"
    )]
    Holes,
    /// An arc over a ring higher than half its width would lean out over the rims.
    #[error(
        "a spherical dome on a ring can be at most as high as half the ring's width; an elliptical one can be higher"
    )]
    RingTooNarrow,
    /// The outline does not close, or an edge has no curve the kernel reads.
    #[error("the face's outline does not close, or an edge has no curve the kernel can read")]
    OpenOutline,
    /// The outline is not star-shaped about its centroid, so the cap would fold (or the sign
    /// of its turn could not be proved).
    #[error("the face's outline is not star-shaped about its centre, so the dome would fold over")]
    NotStar,
    /// The height is zero or negative.
    #[error("the height must be positive")]
    NonPositiveHeight,
    /// The height is not a finite number.
    #[error("the height is not a finite number")]
    NonFiniteHeight,
    /// A spherical dome needs a circular face.
    #[error("a spherical dome needs a circular face")]
    SphericalNeedsCircle,
    /// A dome cut into the body is not built yet.
    #[error("a dome cut into the body is not supported yet")]
    ReverseNotSupported,
}
