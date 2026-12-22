//! A Surface Extend feature may save `edge_distances` (#34041): the distances of its picked edges
//! after the first, one per point of `edges` past the first, in their order (`distance` stays the
//! first edge's); and `tapers`: picked edges whose distance runs from their own at the end nearest
//! `from` to `end` at the other. A feature given one distance saves neither, as before, so older
//! designs need no transformation. The last release warns about the newer format number; it can't
//! read the two fields, so it keeps what it can't read and moves every edge by `distance`, the
//! first edge's, all along it. Where that first distance is a varying one starting at 0, it
//! refuses the feature as it refuses any distance that isn't positive.
