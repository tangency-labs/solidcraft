//! `FeatureKind::SurfaceMoveControlPoints` (Move Control Points, `surface.move_control_points`):
//! control points of one B-spline face of a body moved by an offset. It saves `body`, `face` (a
//! point on the face, with its persistent name in the feature's `face_names`), `net` (`{"u", "v"}`,
//! the net's size when the feature was made), `degree` (`{"u", "v"}`) and `knots` (`{"u": [...],
//! "v": [...]}`, the knot vectors when the feature was made; a rebuild refuses a face whose size,
//! degree or knots differ), `points` (tagged by `kind`: `{"kind": "points",
//! "points": [[u, v], ...]}`, `{"kind": "rows", "rows": [...]}`, `{"kind": "columns", "columns":
//! [...]}` or `{"kind": "region", "u": [first, last], "v": [first, last]}`), `offset` (three length
//! expressions) and `falloff` (`{"radius", "shape": "linear" | "smooth"}`; left out when there is
//! none).
//!
//! Older designs do not contain `SurfaceMoveControlPoints` features and open unchanged. The last
//! release opens a design carrying one with a newer-format warning, reads what it knows, and
//! preserves the unknown feature record on save (`crates/doc/src/newer_file.rs`).
