//! Save a weld's other side where it differs from the arrow side: `other_side`, the other side's
//! own weld type, groove shape, penetration, face and sizes, on a weld on both sides. A weld with
//! the same weld on both sides saves no `other_side`, and older designs have none: their welds
//! are the same on both sides, as before. The last release warns about the newer format and
//! preserves the weld data it cannot read when saving.
