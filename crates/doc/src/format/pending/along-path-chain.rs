//! Save `chain: true` on Plane Along Path and Point Along Path when the path is an edge's whole
//! tangent chain, so the position runs along every edge that continues the picked one smoothly
//! (#26900). A path of one edge or a sketch curve saves no `chain`, and older designs have none:
//! their position runs along the picked edge alone, as before. The last release warns about the
//! newer format and preserves the data it cannot read when saving.
