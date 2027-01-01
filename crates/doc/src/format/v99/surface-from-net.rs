//! `FeatureKind::SurfaceFromNet` (Surface from Net, `surface.from_net`): a sheet body of one face
//! on a B-spline surface given as data. It saves `net`: `degree` (`{"u", "v"}`),
//! `control_points` (rows along u of `[x, y, z]` points in mm, in the feature's component's
//! frame), `knots` (`{"u": […], "v": […]}`, the full knot vectors; left out for clamped uniform)
//! and `weights` (rows laid out as the points; left out for a polynomial surface). The net is
//! data, not expressions.
//!
//! Older designs do not contain `SurfaceFromNet` features and open unchanged. The last release
//! opens a design carrying one with a newer-format warning, reads what it knows, and preserves the
//! unknown feature record on save (`crates/doc/src/newer_file.rs`).
