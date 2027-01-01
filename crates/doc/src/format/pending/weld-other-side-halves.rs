//! Save a weld's face set on each half on its own other side: `face2` in `other_side`, the face of the
//! second half of that side's fillet, its height the size `h2`. A side with one face saves none, and older
//! designs have none: their own other side has one face, whatever the arrow side's halves are. The last
//! release warns about the newer format and preserves the weld data it cannot read when saving.
