//! `surface_match` saves `edge_middle`: the face of the target it goes on from is looked for at the
//! middle of the picked edges themselves (#46635). Releases up to 0.80.0 looked on a chord of the edge,
//! which lies beside an edge whose halves differ in length: between a curved wall and a flat end they
//! then found the flat end alone. A match saved without the field goes on from the face it had, and
//! keeps that when it is edited, unless it is given other edges; older designs need no step. One
//! exception: a saved match that was refused, because no face was found on the chord, is now looked up
//! on the edge too, so it can build.
//!
//! The last release opens a design that has the field with a warning about the newer format. It does not
//! read the field, and keeps it when it saves. It looks on the chord, so a match made since to an edge
//! whose halves differ can come out otherwise there: it goes on from the flat end instead of the wall,
//! or is refused. Every other match is the same there.
