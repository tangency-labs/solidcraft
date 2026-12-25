//! Shell, offset and thicken as one construction (tangency-labs/solidcore#2350): exact
//! or certified face offsets (S1), mitres (S2), their arrangement (S3), the
//! winding-number cavity rule (S4) and extraction (S5) (WR-718).
//!
//! Upstream: none (solidcore-native; the design is SMLib's, approved for SMLib and moved
//! to solidcore; the fork has no code of it).
//!
//! | Rust              | Upstream |
//! |-------------------|----------|
//! | [`arrangement`]   | none (S3: cell complex arrangement of `∂B ∪ Σ` and coincident multiplicities) |
//! | [`bernstein`]     | none     |
//! | [`extract`]       | none (S5: boundary extraction of `∂M`, plane canonicalization, and exact analytic edges) |
//! | [`extract_sheet`] | none (the joined sheet offset: the `d` side of a one-sided thicken, #32027) |
//! | [`folds`]        | none (single-face S3 seams, S4 distance certificates and S5 extraction) |
//! | [`labels`]        | none (S4: winding-number cavity rule, sealed voids, and `NO_ROOM` / `WALLS_TOUCH`) |
//! | [`mitres`]        | none (S2: per-edge mitres, per-vertex mitre graphs, `build_raw_offset_surface`) |
//! | [`sheets`]        | none (S1; replaces `N_SrfOffset` and the fold check) |
//!
//! Built so far: S1 ([`sheets`]), S2 ([`mitres`]), S3 ([`arrangement`]), S4 ([`labels`]), and
//! S5 ([`extract`]). Switching [`crate::offset::offset_executive::p1::OffsetExecutive`]
//! over while deleting its legacy mitre/step-wall/vertex-cap code follows in this series.
//! Until then, S1 runs inside today's executive. For every offset but the local operation, B-spline
//! faces whose offset is not proved regular are refused; a merged inward shell so refused is
//! tried once more with the fold split and its retained cells certified by [`folds`]. A
//! refusal names the largest wall that works
//! where a radius bounds it ([`crate::error::offset::OffsetFailure::Folds`],
//! [`crate::error::offset::OffsetFailure::NotCertified`]). Where the shell and the thicken
//! replace an implicit offset surface before their boolean or stitch, the replacement is its
//! certified B-spline instead of `N_SrfOffset`'s sampled one; the plain offset keeps its
//! implicit offset surfaces.
//!
//! Deviations: not upstream.

pub mod arrangement;
pub mod extract;
pub mod extract_sheet;
pub mod folds;
pub mod labels;
pub mod mitres;

pub use solidcore_kernel::offset::construction::bernstein;
pub use solidcore_kernel::offset::construction::sheets;
