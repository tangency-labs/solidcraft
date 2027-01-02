//! How a Surface Fillet's rounds turn at a sharp edge (#32435): `SurfaceFillet` saves `turn`
//! (`auto` or `swept`) when they are not simply mitred. An older design has no `turn` and keeps
//! its mitres. The last release warns about the newer format number, opens the design and mitres
//! such a fillet.
