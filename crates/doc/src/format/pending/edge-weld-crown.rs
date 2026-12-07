//! Save an edge weld's face bulge or dip: `c` in the weld's sizes, with `h` the face's height at its
//! highest (T344). A convex face rises `c` from its sides to `h` in its middle; a concave one stands
//! `h` at its toes and dips `c` in its middle. Without `c` a convex face rises from nothing at its
//! toes and a concave one dips to the 0.2 mm mark, so older designs build as before. The last release
//! refuses an edge weld with `c` as an unknown size key; it warns about the newer format and keeps
//! the weld data it cannot read when saving.
