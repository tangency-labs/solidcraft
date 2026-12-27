//! `FeatureKind::EditFace` (Edit Face, `surface.edit_face`): one B-spline face of a body
//! displaced in place by an offset field. It saves `body`, `face` (a point on the face, with its
//! persistent name in the feature's `face_names`), `field` (`degree` and `count` as `{"u", "v"}`,
//! `knots` as `{"u": [...], "v": [...]}` on `[0, 1]`, and `vectors`, `count.u * count.v`
//! displacements `[x, y, z]` in mm, row by row) and `made_on` (the face's net `degree` and
//! `count` when the edit was made, and `same_sense` when it was read).
//!
//! The field is applied again on every evaluation, never baked into the face, so an upstream
//! change to the face carries the edit. No saved-model key is added: the feature keeps no report.
//!
//! Older designs do not contain `EditFace` features and open unchanged. The last release opens a
//! design carrying one with a newer-format warning, reads what it knows, and preserves the
//! unknown feature record on save (`crates/doc/src/newer_file.rs`).
