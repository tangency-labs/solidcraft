//! A Fillet's `fit: keep_edge` is read and saved by name again, as in format 78: the concave
//! round past a wall lower than its radius ends on the wall's top edge, tangent to the floor only.
//! The default exact fit carries the wall's plane on and grows the top face to meet the round,
//! as 0.55.0 builds it. It does so too for several such edges in one fillet and for a wall that
//! ends at another low wall, the round ending flat on it, which 0.55.0 refuses; such a round
//! whose edge shares a vertex with another picked edge, or ends on a curved face, ends on the
//! wall's top edge, as `keep_edge` builds it, and the feature's warning says so. This undoes `fillet-keep-edge-reads-exact`, which read
//! `keep_edge` as the exact fit and built the edge-contact round for both. A design saved by
//! 0.55.0 or earlier builds the same body as there. One saved with `fillet-keep-edge-reads-exact`
//! opens with its default rounds carried on, the form the exact fit documents, not the
//! edge-contact form it was saved with, and a `keep_edge` it saved without `fit` stays exact. No
//! step is needed. The last release warns about the newer format number and opens what it can
//! read (`crates/doc/src/newer_file.rs`); it knows `keep_edge`.
