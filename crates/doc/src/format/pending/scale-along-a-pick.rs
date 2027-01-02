//! A `scale` feature with a factor for each axis can carry `along`: the straight edge, line, axis or
//! face one of its three directions is turned onto (#21125), saved as its base point's reference is
//! and found again on each rebuild. `along_axis` says which of the three, 1 for Y and 2 for Z, and
//! is left out for X. Older designs have neither, so nothing in them is rewritten and their scales
//! keep the directions they were made with. The last release opens a design that has them with a
//! warning about the newer format, scales along the directions without the pick, and keeps the
//! fields it cannot read when the design is saved.
