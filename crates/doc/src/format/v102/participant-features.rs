//! `Feature::participant_features` lets `Hole` and primitive boolean features (`Box`, `Cylinder`,
//! `Sphere`, `Torus`, `Cone`, `Wedge`) reference upstream features by id alongside static
//! `participants` so evaluation dynamically resolves every live body created or modified by those
//! features when upstream counts change. Older designs omit this field and default it to empty,
//! keeping static participant-body selection unchanged. The last release opens a design carrying
//! this field with a warning and preserves what it cannot read.
