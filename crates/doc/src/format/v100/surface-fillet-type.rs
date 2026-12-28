//! A Surface Fillet's cross-section (#32435): `SurfaceFillet` saves `section` (`chord` or
//! `curvature`) when its round is not the circular one. An older design has no `section` and
//! keeps its circular round. The last release warns about the newer format number, opens the
//! design and builds such a fillet circular.
