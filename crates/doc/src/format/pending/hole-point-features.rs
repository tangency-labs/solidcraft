//! `SketchPoints` (used by `FeatureKind::Hole`) adds `point_features: Vec<FeatureId>` and
//! `excluded_points: Vec<ExcludedSketchPoint>` so a Hole can dynamically track all live hole-site
//! points (standalone points and circle centres) of one or more upstream Sketch features on every
//! rebuild while still allowing individual points to be excluded by their own point id. Older
//! designs omit both fields and rebuild identically from `sketch` / `ids`. Older builds warn about
//! the newer format number and ignore the unknown fields.
