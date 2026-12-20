//! A `SurfaceExtend` in law mode can say which face beside its edges the strip leaves (`face`, a
//! point on it, #35407), and a law extension off edges between two faces (a solid's edges, a
//! sheet's seams) builds the strip alone as a new body, leaving the body it leaves as it is.
//! Older designs have no `face`, and every law extension in them is off boundary edges (edges
//! between two faces were refused), so nothing in them is rewritten and each builds as before.
//! The last release opens a design that has one with a warning about the newer format, keeps the
//! feature's `face` as raw data it cannot read, and saves it back as it was
//! (`crates/doc/src/newer_file.rs`); it refuses the extension off edges between two faces, as it
//! always did.
