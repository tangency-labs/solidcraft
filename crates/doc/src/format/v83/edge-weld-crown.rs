//! Save an edge weld's face bulge or dip: `c` in the weld's sizes, with `h` the face's height at its
//! highest (T344). A convex face rises `c` from its sides to `h` in its middle; a concave one stands
//! `h` at its toes and dips `c` in its middle. Without `c`, `h` keeps its older meaning (a convex
//! face's height, a concave face's dip below its toes), so older designs build as before. The last release
//! refuses an edge weld with `c` as an unknown size key; it warns about the newer format and keeps
//! the weld data it cannot read when saving.
