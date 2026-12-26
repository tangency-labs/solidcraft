//! A Rectangular or Circular Pattern can copy picked faces: the pattern feature saves `faces`
//! (the picks) and `faces_body` (their body), with no `features`, `bodies` or `components`.
//! Older designs have no such pattern and need no step. The last release warns about the newer
//! format number, ignores both fields and shows such a pattern in error ("no features selected").
