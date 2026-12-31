//! `FeatureKind::SurfaceConvertToNurbs` (Convert to NURBS, `surface.convert_to_nurbs`): faces of a
//! body put on their exact NURBS forms. It saves `body` and `faces` (points on the faces, with
//! their persistent names in the feature's `face_names`).
//!
//! Older designs do not contain `SurfaceConvertToNurbs` features and open unchanged. The last
//! release opens a design carrying one with a newer-format warning, reads what it knows, and
//! preserves the unknown feature record on save (`crates/doc/src/newer_file.rs`).
