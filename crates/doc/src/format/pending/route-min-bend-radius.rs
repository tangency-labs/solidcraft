//! A cable route can save `min_bend_radius` in mm for `route.check` (#3719). This is a
//! design target, not a corner rounding or a constraint on the solved cable. Older routes
//! have no target and keep their original paths and checks. The last release opens the
//! newer format with a warning and keeps the unknown field when saving (`newer_file.rs`).
