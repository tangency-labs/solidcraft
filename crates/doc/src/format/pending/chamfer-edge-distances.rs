//! A chamfer saves `edge_distances` when each picked edge is cut at its own distance in one blend: a
//! list of lengths, one per picked edge in the order of `edges` (an equal, mitred chamfer of the
//! picked edges alone). Absent, the default, every edge takes `distance`, as designs before this
//! change were built. An older design has none. The last release warns about this newer design
//! format and keeps the field it cannot read.
