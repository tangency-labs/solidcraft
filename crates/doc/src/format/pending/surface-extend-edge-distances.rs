//! A Surface Extend feature may save `edge_distances` (#34041): the distances of its picked edges
//! after the first, one per point of `edges` past the first, in their order (`distance` stays the
//! first edge's); and `tapers`: picked edges whose distance runs from their own at the end nearest
//! `from` to `end` at the other. A feature given one distance saves neither, as before, so older
//! designs need no transformation. The last release warns about the newer format number; it can't
//! read the two fields, so it keeps what it can't read and moves every edge by `distance`, the
//! first edge's, all along it. Where that first distance is a varying one starting at 0, it
//! refuses the feature as it refuses any distance that isn't positive.
//! With either, the feature also saves `distances_saved_with`: the `distance` and the `edges` they
//! go with, and in `settings` its `mode` and `neighbours` where they aren't the default ones. An
//! older build writes all three back as they came, whatever it did to the feature; where its
//! distance, edges or those settings are not the same any more, or it goes up to a target, this
//! build drops them with a warning, and every edge moves by `distance`, as that build showed.
