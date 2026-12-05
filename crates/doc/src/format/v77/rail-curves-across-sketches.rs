//! A guide rail (of a `Loft`, `SurfaceLoft`, `Sweep` or `SurfaceSweep`) may join the curves of
//! several sketches (#15267): a rail curve picked in a sketch other than the rail's own `sketch`
//! is saved in its `curves` as `{"sketch": <sketch>, "curve": <id>}`, as a sweep path's curve of
//! another sketch is, while a curve of the rail's own sketch keeps saving as its id alone.
//!
//! An older design has only plain ids, so it is not rewritten and opens as before. The last
//! release opens a design that has such a rail with a warning about the newer format, opens what
//! it can read and keeps the rest.
