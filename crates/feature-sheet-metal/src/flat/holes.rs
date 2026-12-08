//! Holes in a sheet's flat pattern: whether two circles are one hole, and where a note naming a hole
//! goes beside it.
//!
//! Not upstream (SolidCraft's press-in hardware, which keeps a hole's hardware by the hole's circle
//! in the flat and writes its name beside it in the flat pattern's drawing, moved into the kernel so
//! the layers above compute no geometry, docs/layers.md §1).
//!
//! Deviations: none (no upstream counterpart). No recursion.

use cad_values::Vec2;

pub use solidcraft_kernel::affine::{note_beside, same_circle};

/// A circle in the flat: its centre and its radius.
pub type Circle = (Vec2, f64);
