//! Plain CAD values that belong to no kernel (docs/layers.md, "Neutral values"): vectors and
//! points ([`Vec2`], [`Vec3`]), sketch planes ([`Plane`]) and planar profiles ([`Seg2`],
//! [`Loop2`], [`Region2`]), how exactly a drawn curve stands for its source ([`CurveAccuracy`]),
//! a body's face and edge history ([`history`]), a blend face's definition ([`blend`]), the
//! portable B-rep record with its structural validation ([`brep`]), curve queries' answers
//! ([`curve_query`]), planar projections and outlines ([`projection`]) and screw threads of the
//! catalogue ([`threads`]). A kernel and the applications built on it name the same types, so an
//! application that talks to its kernel through an interface needs no kernel crate for them.
//! `solidcore-record` re-exports them under its own paths.
//!
//! Like the record, this crate computes no geometric quantity: no square roots, trigonometry,
//! dot or cross products, normalising or solves (clippy `disallowed-methods`, this crate's
//! `clippy.toml`). Those are a kernel's.
#![forbid(unsafe_code)]
#![deny(clippy::disallowed_methods)]

pub mod accuracy;
// The B-rep record is the exchange format, moved as it is (solidcore-record re-exports it as
// `brep`): each type says what it is, its formula and its SMLib and STEP counterparts, so fields
// and variants are not documented one by one, as in the record.
#[allow(missing_docs)]
pub mod brep;
pub mod curve_query;
// The blend definitions are the record's wire format, moved as they are (solidcore-record
// re-exports them as `brep::blend`); as in the record, fields are not documented one by one.
#[allow(missing_docs)]
pub mod blend;
// The history types are the record's wire format, moved as they are (solidcore-record re-exports
// them as `brep::history`): each type says what it is, and its fields are the names it says, so
// fields are not documented one by one, as in the record.
#[allow(missing_docs)]
pub mod history;
pub mod plane;
// Profiles are SolidCraft's sketch wire format, carried over as it is: each variant says what it
// is and its fields are the names in its formula.
#[allow(missing_docs)]
pub mod profile;
pub mod projection;
#[doc(hidden)]
#[allow(missing_docs)]
pub mod tagged;
pub mod threads;
pub mod vec;

pub use accuracy::CurveAccuracy;
pub use plane::Plane;
pub use profile::Loop2;
pub use profile::MAX_BEZIER_CTRL;
pub use profile::MAX_BEZIER_DEGREE;
pub use profile::Region2;
pub use profile::Seg2;
pub use vec::Vec2;
pub use vec::Vec3;
