//! The math of SolidCraft's 3D Brush ink (`sketch.brush_3d`): where a stroke drawn over the
//! model lies. The brush finds which faces its samples meet (the kernel's exact ray hits); this
//! crate computes only on the points and normals it found.

pub mod faces;
