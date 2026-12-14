//! A drawing's centre line can run between two straight edges instead of through two points: it
//! saves `between`, the two edges by their persistent names, in place of `a` and `b`, and is drawn
//! midway between the edges when they are parallel, else halving the angle between them, over the
//! length both share. A line through points saves `a` and `b` as before, byte for byte, and an
//! older drawing has no `between`, so nothing in it is rewritten. The last release (v0.64.0) warns
//! about the newer drawing format, opens what it can read and keeps each line between edges as it
//! was saved, through a save, without drawing it (`crates/doc/src/newer_file.rs`,
//! `drawing/newer.rs`).
//!
//! A drawing can save `centre_style`: how its centre marks and lines are drawn, as lengths on paper
//! (`extension_mm`, how far automatic marks and lines run past their circle or ends; `gap_mm`, the
//! gap between a mark's small cross and its arms; `mark_mm`, that small cross's size; `break_mm`,
//! the break each side of a dimension's line or text that a mark or line crosses). It is saved
//! only when the drawing has a style of its own; a drawing at the default saves none, as before, and
//! an older drawing has none, so nothing in it is rewritten. The last release (v0.64.0) warns about
//! the newer drawing format, opens the drawing and draws its centre marks and lines as it always did:
//! automatic ones 2 mm past their circle or ends, every mark one stroke each way, each broken 1 mm
//! each side of a dimension it crosses. It keeps `centre_style` as it was saved, through a save,
//! as a field it doesn't understand (`drawing/newer.rs`).
