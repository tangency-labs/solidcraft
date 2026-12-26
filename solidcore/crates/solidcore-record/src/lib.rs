//! Geometry as data (docs/layers.md, "Record"): the portable B-rep record with its serde form
//! and structural validation ([`brep`]), its history and metadata records, the native body
//! file ([`native`]), and the plain data of vectors ([`Vec2`], [`Vec3`]), sketch planes
//! ([`Plane`]) and planar profiles ([`Seg2`], [`Loop2`], [`Region2`]), and STEP's Part 21
//! exchange structure as parsed from a file with the units of its representation contexts and
//! its Part 42 curves and surfaces ([`step`]), a sheet metal part's surfaces and its flat
//! pattern ([`develop`]), frame-stock paths, trimmed members and gussets ([`frame`]), hole stacks
//! through touching bodies ([`hole_stacks`]), curve queries' answers ([`curve_query`]), the curves
//! an export writes beside its bodies ([`curve_set`]), planar
//! projections and outlines ([`projection`]), round-tube copes ([`tube_cope`]), and how exactly
//! a drawn curve stands for its source ([`CurveAccuracy`]).
//!
//! The record computes no geometric quantity: no square roots, trigonometry, dot or cross
//! products, normalising or solves (clippy `disallowed-methods`, this crate's `clippy.toml`). It
//! depends on no geometry or maths crate. Evaluating, measuring and checking the geometry a
//! record holds is the kernel's.
#![forbid(unsafe_code)]
#![deny(clippy::disallowed_methods)]

// The record's types are SolidCraft's wire format, carried over as it is: each type says what it
// is, its formula and its SMLib and STEP counterparts, and its fields are the names in that
// formula (SolidCraft's docs/native-brep.md), so fields and variants are not documented one by
// one.
pub mod accuracy;
#[allow(missing_docs)]
pub mod brep {
    //! The portable B-rep record: its types and structural validation are plain data in
    //! `cad-values` (docs/design/kernel-layer.md §3, "The neutral crate"), re-exported here so
    //! every `solidcore_record::brep` path stays as it was. The native file's envelope is the
    //! record's own.
    pub use cad_values::brep::*;
    pub mod envelope;
}
/// Curve queries' answers: plain data in `cad-values`, under the record's path.
pub use cad_values::curve_query;
pub mod curve_set;
// A sheet metal part's surfaces are SolidCraft's saved-model wire format, carried over as it is:
// each type says what it is, and its fields are the names it says.
#[allow(missing_docs)]
pub mod facets;
pub mod native;
pub mod plane;
// Profiles are SolidCraft's sketch wire format, carried over as it is: each variant says what it
// is and its fields are the names in its formula.
#[allow(missing_docs)]
pub mod profile;
/// Planar projections and outlines: plain data in `cad-values`, under the record's path.
pub use cad_values::projection;
pub mod step;
/// Screw threads of the catalogue as data: plain data in `cad-values`, under the record's path.
pub use cad_values::threads;
pub mod vec;

pub use accuracy::CurveAccuracy;
pub use plane::Plane;
pub use profile::BoundaryLoop;
pub use profile::InputBoundary;
pub use profile::Loop2;
pub use profile::MAX_BEZIER_CTRL;
pub use profile::MAX_BEZIER_DEGREE;
pub use profile::Region2;
pub use profile::RegionWithHistory;
pub use profile::Seg2;
pub use vec::Vec2;
pub use vec::Vec3;
