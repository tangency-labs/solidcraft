//! Save a weld's blended toes on its own other side: `blend_toes` in `other_side`, true when that
//! side's toes are blended, whatever the arrow side's are. Older designs have none, and built such a
//! side with the arrow side's toes: a fillet or butt other side of a weld with blended toes gets
//! `blend_toes` as it is read (`keep_blended_toes` in `format.rs`; no step is needed), so it keeps its
//! size. A side without them saves none. The last release warns about the newer format and preserves
//! the weld data it cannot read when saving.
