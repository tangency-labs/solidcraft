//! Blend curves: one Bézier that joins two curves with a requested continuity order, by Hermite
//! interpolation of each reference curve's position and derivatives at the joints. This is the
//! geometry `sketch.blend_curve` builds; the maths is the kernel's ([`cad_geom::hermite`]), shared
//! with the 3D Blend Curve.

pub use cad_geom::hermite::hermite_bezier;
