//! A dome's shape and its refusals (`topology::brep::dome`'s, named by ops' error).

/// The shape of a dome on a circular or outlined face.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DomeShape {
    /// The quarter-ellipse meridian: on a circle, the half ellipsoid of revolution.
    Elliptical,
    /// The sphere through the rim and the apex, on a circle: a spherical cap.
    Spherical,
}

/// Why a dome is refused: neutral (`cad-refusals`), so an application names it without a kernel.
pub use cad_refusals::DomeRefusal;
