//! `FeatureKind::SurfaceRebuild` (Rebuild Surface, `surface.rebuild`): the B-spline faces of a
//! body refitted to a degree and a number of spans in u and v, within a tolerance. It saves
//! `body`, `faces` (points on the faces, with their persistent names in the feature's
//! `face_names`), `degree` and `spans` (each `{"u", "v"}`), `tolerance` (a length expression) and
//! `continuity` (`"g0"`; left out for the default `"keep"`).
//!
//! Older designs do not contain `SurfaceRebuild` features and open unchanged. The last release
//! opens a design carrying one with a newer-format warning, reads what it knows, and preserves the
//! unknown feature record on save (`crates/doc/src/newer_file.rs`).
//!
//! A design's saved model keeps each rebuild's report with the state after it (`net_edits`: each
//! rebuilt face's nets and certified bound, each edge's kind, movement and angle after), so a
//! design opened from its saved model has the bounds as they were proved, not proved again. Any
//! build reads the key, not only the one that wrote it: a feature's saved state is kept across
//! builds while the result-family versions it was made with still match
//! (`SavedModel::up_to_first_changed`), and is evaluated again from the first feature whose
//! versions differ.
//!
//! A saved model without the key (every one written before this change) has no rebuild report
//! in it, and reads as an empty map: no build that wrote such a model had Rebuild Surface, so no
//! kept state is a rebuild's.
