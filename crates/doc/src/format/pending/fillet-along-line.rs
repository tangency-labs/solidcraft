//! A fillet's `overflow` can be `along_line`: the round of one picked edge is one
//! cylinder along the edge's whole line, over the edges that carry the line on with faces at other
//! angles, where each edge's own round would leave steps. A new fillet saves it only where it is made
//! so, or would be with Tangent Chain on. An older design has none, and its fillets rebuild as they were. The last release does not know
//! the word: it warns about the newer format, keeps such a fillet in its place on the timeline
//! without building it, and saving loses nothing.
