//! A curve projected onto a face (a sketch link `on_surface`) may save `"past_edge": true`: the
//! part of the curve that runs past the face's edge goes on along the face's surface continued,
//! until the curve ends, instead of stopping at the edge. A design saved before has no
//! `past_edge`, and its projections stop at the face's edge as they always did. The last release
//! warns about the newer format number, opens what it can read and keeps the rest (its
//! projections with `past_edge` stop at the face's edge).
