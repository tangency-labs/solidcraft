//! Curved From Object extents now sweep the picked surface at both ends.
//! Older designs are evaluated with this geometry correction, without a flat-start fallback.
//! The last release opens newer designs with a warning and preserves unknown data
//! through `crates/doc/src/newer_file.rs`. No new fields or migration are needed.
