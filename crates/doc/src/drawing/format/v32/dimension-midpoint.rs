//! A drawing's named point (`ModelPoint`) can now be the middle of a straight edge: a corner of one
//! named edge saved with `"end_of_first": "midpoint"`, in dimensions, manual centre lines, notes and
//! placed symbols (#32542). Older drawings have no such point and open unchanged; nothing in them is
//! rewritten. The last release (v0.69.0) doesn't know the `midpoint` value: it warns about the newer
//! drawing format number, opens the rest of the drawing, and sets aside each record with a midpoint,
//! keeping it as it was saved through a save (`crates/doc/src/newer_file.rs`, `drawing/newer.rs`).
