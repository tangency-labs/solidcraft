//! `surface_match` saves `edge_middle`: the face of the target it goes on from is looked for at the
//! middle of the picked edges themselves (#46635). Releases up to 0.80.0 looked on a chord of the edge,
//! which lies beside an edge whose halves differ in length: between a curved wall and a flat end they
//! then found the flat end alone. A match saved without the field goes on from the face it had, and
//! keeps that when it is edited, unless it is given other edges; older designs need no step. The last
//! release opens a design that has it with a warning about the newer format, and builds the match as it
//! always did.
