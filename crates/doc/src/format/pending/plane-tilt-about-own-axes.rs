//! An at-angle plane may save `about` (`"x"` or `"y"`): it turns about its base's own x or y axis
//! as the base is on each evaluation (Offset Plane's tilts, #18489). Older designs have no such
//! field and need no migration. The last release opens such a design with a warning, turns about
//! the saved `axis_dir` in its place (the same plane while the base keeps its orientation), and
//! keeps `about` on save (`crates/doc/src/newer_file.rs`).
