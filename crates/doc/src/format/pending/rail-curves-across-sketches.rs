//! A guide rail (of a `Loft`, `SurfaceLoft`, `Sweep` or `SurfaceSweep`) may join the curves of
//! several sketches (#15267): a rail curve picked in a sketch other than the rail's own `sketch`
//! is saved in its `curves` as `{"sketch": <sketch>, "curve": <id>}`, as a sweep path's curve of
//! another sketch is, while a curve of the rail's own sketch keeps saving as its id alone. An
//! older design has only plain ids, so it needs no rewrite; a build before this change opens such
//! a design with a newer-format warning and cannot read the rail it cannot place.
