//! Adds optional `curve_features: Vec<FeatureId>` on `ThinWall` (Extrude thin mode) and
//! `FeatureKind::Rib` (both Rib and Web) so downstream walls can follow upstream sketch features
//! dynamically on rebuild when curves or sketch patterns change.
//!
//! Older designs without `curve_features` default to an empty list and behave identically.
//! The last release opens a design carrying this field with a newer-format warning and keeps
//! fields it cannot read.
