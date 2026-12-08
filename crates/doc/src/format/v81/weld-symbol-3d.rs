//! Save where a weld's symbol sits in the 3D view (T309): `symbol_place` on a weld, with `along`
//! (where the arrow lands along the joint) and `offset` (the symbol's elbow from the arrow), set
//! when the user moves them. A symbol never moved saves no `symbol_place`; older designs have
//! none, and their symbols show at the default place. The last release warns about the newer
//! format and preserves the weld data it cannot read when saving.
