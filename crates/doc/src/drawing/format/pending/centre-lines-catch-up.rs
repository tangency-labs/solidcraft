//! A drawing's centre line can run between two straight edges instead of through two points: it
//! saves `between`, the two edges by their persistent names, in place of `a` and `b`, and is drawn
//! midway between the edges when they are parallel, else halving the angle between them, over the
//! length both share. A line through points saves `a` and `b` as before, byte for byte, and an
//! older drawing has no `between`, so nothing in it is rewritten. The last release (v0.64.0) warns
//! about the newer drawing format, opens what it can read and keeps each line between edges as it
//! was saved, through a save, without drawing it (`crates/doc/src/newer_file.rs`,
//! `drawing/newer.rs`).
