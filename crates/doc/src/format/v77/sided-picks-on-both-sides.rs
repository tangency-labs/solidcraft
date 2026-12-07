//! A profile saved by the sides of its curves (`{"type": "sided_curves", ...}`, or a `curves`
//! pick's `sides`) may save `"side": "both"` for a curve the region lies on both sides of, such as
//! a line that cuts a ring open into a C: the region's outline runs along it once each way. Twins
//! picked by index beside such a region were saved as plain indices, which a parameter change
//! that renumbers the regions turned into other regions; a `curves` pick saved that loop by its
//! curves alone. Older designs keep the picks they saved, so nothing is rewritten. The last
//! release warns about the newer format number, opens the design and keeps a feature with such a
//! pick as a feature it can't read.
