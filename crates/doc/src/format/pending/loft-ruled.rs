//! `FeatureKind::Loft` adds an optional `ruled: bool` field (omitted when false). When true, a loft
//! through three or more sections connects consecutive sections with straight (degree-1,
//! piecewise-linear) walls instead of a smooth spline. Older designs omit `ruled` and default to
//! `false`, keeping their existing smooth loft behaviour. The last release opens a design with
//! `ruled: true` with a newer-format warning, drops the unknown field while rebuilding smoothly,
//! and preserves it when re-saving (`crates/doc/src/newer_file.rs`).
