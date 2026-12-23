//! A profile selection may now save curve sides for up to 1,024 regions together, in either
//! `sided_curves` or the `sides` of a `curves` pick. The previous limit was 128. Older designs
//! keep their original picks without conversion. The last release warns about the newer format,
//! opens what it can read and preserves a feature with more sided regions than it can read.
