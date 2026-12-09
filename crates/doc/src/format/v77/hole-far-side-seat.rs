//! A `hole` feature can save a seat on its far side (#17908): `far`, a counterbore
//! (`cb_diameter`, `cb_depth`) or a countersink (`cs_diameter`, `cs_angle`) cut into the face the
//! hole comes out of. Older designs have no `far`: their holes have no far seat and nothing in them
//! is rewritten. The last release opens a design that has this with a warning about the newer
//! format, builds the hole without its far seat, and puts `far` back in the file when saving.
