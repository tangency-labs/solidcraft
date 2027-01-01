//! A curve of a `SurfaceNetwork` (Boundary Surface through a curve network), an edge in a `Patch`'s
//! `continuity` and a `SurfaceMatch` can save `mirror`: the curve, the edge or the match's picked
//! edges lie in a mirror plane, which the surface leaves square to it, so that its mirror image
//! carries on from it smoothly (#40202). It holds `plane`, the plane picked, or nothing where the
//! plane is found from the curve. It is saved only when chosen. A network curve may have a
//! `strength` beside it, as one with `g1` or `g2` has; a patch's edge has `g` beside it, always
//! `g0`; a match has `order` beside it, always `g1`, and its `target` may be its own `body`.
//!
//! An older design is not rewritten: without `mirror` every curve, edge and match builds as before.
//! The last release opens a design that has it with a warning about the newer format, builds those
//! curves and edges with position only and a match tangent to its target, and keeps what it cannot
//! read.
