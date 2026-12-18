//! `SketchPoints` (used by `FeatureKind::Hole`) adds `point_features: Vec<FeatureId>` so a Hole
//! can dynamically track every live hole-site point (standalone points and circle centres) across
//! one or more upstream Sketch features on every rebuild. Older designs omit `point_features` and
//! default it to empty, keeping static `sketch` + `ids` selection unchanged. The last release opens
//! a design carrying this field with a warning and preserves what it cannot read.
