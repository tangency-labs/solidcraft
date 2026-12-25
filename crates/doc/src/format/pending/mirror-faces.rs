//! A Mirror can copy picked faces, as a Rectangular or Circular Pattern can: the mirror feature
//! saves `faces` (the picks) and `faces_body` (their body), with no `features` or `bodies`.
//! Older designs have no such mirror and need no step. The last release warns about the newer
//! format number, ignores both fields and shows such a mirror in error ("no features selected").
