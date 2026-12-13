//! Shell, offset and thicken as one construction (tangency-labs/solidcore#2350): exact
//! or certified face offsets (S1), mitres (S2), their arrangement (S3), the
//! winding-number cavity rule (S4) and extraction (S5) (WR-718).
//!
//! Upstream: none (solidcore-native; the design is SMLib's, approved for SMLib and moved
//! to solidcore; the fork has no code of it).
//!
//! | Rust              | Upstream |
//! |-------------------|----------|
//! | [`bernstein`]     | none     |
//! | [`mitres`]        | none (S2 part (a): core types, S1 sheet prep, certified closedness) |
//! | [`sheets`]        | none (S1; replaces `N_SrfOffset` and the fold check) |
//!
//! Built so far: S1 ([`sheets`]) and S2 part (a) ([`mitres`]: core types, per-face sheet
//! preparation, and certified closedness verification). The remaining S2 parts (edges,
//! vertices + `build_raw_offset_surface`) and S3–S5 (arrangement, winding-number cavity
//! rule, extraction, and switching [`crate::offset::offset_executive::p1::OffsetExecutive`]
//! over while deleting its legacy mitre/step-wall/vertex-cap code) follow in this series.
//! Until then, S1 runs inside today's executive. For every offset but the local operation, B-spline
//! faces whose offset is not proved regular are refused, naming the largest wall that works
//! where a radius bounds it ([`crate::error::offset::OffsetFailure::Folds`],
//! [`crate::error::offset::OffsetFailure::NotCertified`]). Where the shell and the thicken
//! replace an implicit offset surface before their boolean or stitch, the replacement is its
//! certified B-spline instead of `N_SrfOffset`'s sampled one; the plain offset keeps its
//! implicit offset surfaces.
//!
//! Deviations: not upstream.

pub mod mitres;

pub use solidcore_kernel::offset::construction::bernstein;
pub use solidcore_kernel::offset::construction::sheets;
