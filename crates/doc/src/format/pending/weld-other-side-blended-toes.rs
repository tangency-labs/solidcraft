//! Save a weld's blended toes on its own other side: `blend_toes` in `other_side`, true when that
//! side's toes are blended, whatever the arrow side's are. Older designs have none: their own other
//! side is not blended. A side without them saves none. The last release warns about the newer
//! format and preserves the weld data it cannot read when saving.
