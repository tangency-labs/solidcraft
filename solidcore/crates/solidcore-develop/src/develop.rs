//! Development: a developable surface laid flat by a map that keeps lengths and angles, and the
//! flat folded back onto the surface.
//!
//! A surface develops when its Gaussian curvature is zero: then a map of it onto the plane keeps
//! every length (an isometry, Gauss's Theorema Egregium), and that map is its chart
//! ([`chart::Chart`]). The development of a surface at a depth along its normal is the chart of
//! its offset there, the neutral surface: a developable surface's offset is developable (it has
//! the same rulings and the same normal along each). [`rigid::Rigid2`] moves a chart's image in
//! the flat without changing it, so the developments of neighbouring faces can be laid edge to
//! edge. [`fold`] takes a flat region back onto its surface. [`tangent`] lays the plane or the
//! cylinder tangent to a piece along a ruling edge to edge with it.
//!
//! Classes (docs/definitions-and-certificates.md §5):
//! - **exact:** a plane, a right circular cylinder and a right circular cone, whose charts are
//!   closed forms, and the images of the lines of their parameters that the charts keep a line
//!   or a circular arc (every straight parameter segment on a plane or a cylinder; a ruling or a
//!   parallel on a cone);
//! - **certified:** every other developable surface and curve: a B-spline surface certified to
//!   lie flat on its knot cells ([`flat`]), and an edge on it developed as Hermite spans each
//!   proved within its bound ([`edge`]). A surface stored in floating point is developable only
//!   up to its own rounding, so the certificate that it lies flat is "K = 0 within the
//!   representation's rounding": its stored coordinates are widened by `γ_7` of the net's
//!   largest coordinate (one rounded affine map of an exact developable's net) before the
//!   Gaussian curvature's numerator is enclosed;
//! - **refused:** a surface whose Gaussian curvature is not zero
//!   ([`DevelopFailure::NotDevelopable`]).
//!
//! [`hermite`] carries a space curve into the flat as cubic pieces each proved within a tolerance
//! of it, for a caller that maps the curve itself.
//!
//! No type here names a use of the development: the surface, the depth and the motion are the
//! whole input.
//!
//! Upstream: none (not in SMLib). The closed forms of the plane's, cylinder's and cone's charts
//! and the rigid motion of the plane are the classical developments of the references below.
//!
//! References: M. P. do Carmo, *Differential Geometry of Curves and Surfaces* (1976), §4-2
//! (isometries, the developable surfaces), §4-3 (Theorema Egregium); H. Pottmann, J. Wallner,
//! *Computational Line Geometry* (2001), §6.1 (developable surfaces, their offsets).
//!
//! | Rust                 | Upstream |
//! |----------------------|----------|
//! | [`chart`]            | (none)   |
//! | [`rigid`]            | (none)   |
//! | [`flat`]             | (none)   |
//! | [`fold`]             | (none)   |
//! | [`edge`]             | (none)   |
//! | [`face`]             | (none)   |
//! | [`inverse`]          | (none)   |
//! | [`spiral`]           | (none)   |
//! | [`spread`]           | (none)   |
//! | [`stretched`]        | (none)   |
//! | [`tangent`]          | (none)   |
//! | [`walk`]             | (none)   |
//! | [`onto`]             | (none)   |
//! | [`hermite`]          | (none)   |
//! | [`DevelopFailure`]   | (none)   |
//!
//! Deviations: no upstream counterpart. No recursion.

pub use crate::error::develop::DevelopFailure;

pub(crate) mod cells;
pub mod chart;
pub mod edge;
pub mod face;
pub mod flat;
pub mod fold;
pub mod hermite;
pub mod inverse;
pub mod onto;
pub(crate) mod patch;
pub mod rigid;
pub(crate) mod segment;
pub mod spiral;
pub mod spread;
pub mod stretched;
pub mod tangent;
#[cfg(test)]
pub(crate) mod test_surfaces;
pub mod trace;
pub mod walk;
