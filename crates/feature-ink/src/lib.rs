//! SolidCraft's 3D Brush ink (`sketch.brush_3d`): where a stroke drawn over the model lies. The
//! brush finds which faces its samples meet (the kernel's exact ray hits); this crate chooses how
//! those hits make a stroke (which hits to keep, where it splits) and takes the geometry, the
//! plane hit and the lift off a face, from `cad_geom`.

pub mod faces;
