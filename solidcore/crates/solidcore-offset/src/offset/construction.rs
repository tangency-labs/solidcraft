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
//! | [`mitres`]        | none (S2; pure-function mitres, step walls, vertex graphs, closedness) |
//! | [`sheets`]        | none (S1; replaces `N_SrfOffset` and the fold check) |
//!
//! Built so far: S1 ([`sheets`]) and S2 ([`mitres`]). The stages after S2 (S3 to S5:
//! arrangement, winding-number cavity rule, extraction) are not built yet; until they are,
//! S1 runs inside today's executive while S2 builds and verifies the closed raw offset
//! surface independently. For every offset but the local operation, B-spline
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
