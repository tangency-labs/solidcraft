//! An at-angle plane may be built from one line (#17274): its base is a perpendicular plane
//! through the line, square to a `sketch_plane` reference (the plane the line's sketch lies on,
//! found again on each evaluation), and its `line` may be a `sketch_curve`. Older designs have
//! neither and need no migration. The last release opens such a design with a warning; it can't
//! read the feature, which reports an error there, and saving keeps it
//! (`crates/doc/src/newer_file.rs`).
