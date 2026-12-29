//! `FeatureKind::SurfaceInsertKnot` (Insert Knot, `surface.insert_knot`) and
//! `FeatureKind::SurfaceRemoveKnots` (Remove Knots, `surface.remove_knots`): a B-spline face's
//! knots inserted or removed in place (#26034 step 4). Insert Knot saves `body`, `face` (a point
//! on the face, with its persistent name in the feature's `face_names`), `direction` (`"u"` or
//! `"v"`), `value` (a number on the face's own parameters), `times` (left out for 1) and `made_on`.
//! Remove Knots saves `body`, `face`, `knots` (each `{direction, value, times?}`; left out for every
//! removable knot), `made_on` (left out with `knots`), `tolerance` (a length expression) and
//! `continuity` (`"g0"`; left out for the default `"keep"`).
//!
//! `made_on` is the net the knots were read on: `degree`, `count` (each `{u, v}`) and `same_sense`,
//! as Edit Face saves them, `knots` (`{u: [...], v: [...]}`) and `runs` (`{u, v}`, the vectors the
//! surface moves by with u and with v at the picked point; left out where they were not read). An
//! edit upstream can hand the face on with u and v swapped (#36719); the knots then go along the
//! same direction of the face, or the feature fails where `made_on` can't tell the two apart.
//!
//! Older designs do not contain these features and open unchanged. The last release opens a
//! design carrying one with a newer-format warning, reads what it knows, and preserves the
//! unknown feature record on save (`crates/doc/src/newer_file.rs`).
//!
//! A design's saved model keeps each knot edit's report with the state after it, in the
//! `net_edits` map Rebuild Surface saves its reports in (the face's net before and after with its
//! certified bound, each edge's kind, movement and angle after), so no key is added.
