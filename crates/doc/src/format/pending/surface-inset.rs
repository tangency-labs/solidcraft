//! A `SurfaceInset` feature (Inset Surface, #34969): `body` (a surface body of one face),
//! `distance` (an expression, a length) and `keep` (points on the regions to keep, in the body's
//! own frame). It trims the face back from its edges by the distance measured along it, the
//! surface unchanged. A new feature type: older designs have none, so nothing is rewritten. The
//! last release warns about the newer format number, cannot build the feature (it reports the
//! unknown feature type) and keeps it when saving.
