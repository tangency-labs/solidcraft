//! A curve of a `SurfaceNetwork` (Boundary Surface through a curve network) on a body's edges,
//! with `continuity` `g1` or `g2`, can save a `strength`: a unit-less expression, a factor on the
//! length of the surface's tangent across that curve (#24168). It is saved only when given; a
//! strength of 1 is the surface as before.
//!
//! An older design is not rewritten: without `strength` every curve builds at strength 1, as
//! before. The last release opens a design that has it with a warning about the newer format,
//! builds those curves at strength 1, and keeps what it cannot read.
