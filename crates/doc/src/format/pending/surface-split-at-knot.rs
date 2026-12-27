//! `FeatureKind::SurfaceSplitAtKnot` (Split at Knot, `surface.split_at_knot`): a B-spline face split
//! along the line where one of its parameters has a value (#35415). It saves `body`, `face` (a point
//! on the face, with its persistent name in the feature's `face_names`), `direction` (`"u"` or
//! `"v"`), `value` (a number on the face's own parameters) and `made_on`, the net they were read on:
//! `degree`, `count` (each `{u, v}`), `same_sense`, `knots` (`{u: [...], v: [...]}`) and `runs`
//! (`{u, v}`, the vectors the surface moves by with u and with v at the picked point), from which a
//! later evaluation tells whether the face's u and v were swapped upstream, or refuses the split.
//!
//! Older designs do not contain this feature and open unchanged. The last release opens a design
//! carrying one with a newer-format warning, reads what it knows, and preserves the unknown feature
//! record on save (`crates/doc/src/newer_file.rs`).
