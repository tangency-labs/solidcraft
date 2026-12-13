//! Save `chain: true` on Plane Along Path and Point Along Path when Tangent chain is on, so an
//! edge path runs along every edge that continues the picked one smoothly (#26900). With it off
//! nothing is saved, and older designs have none: their position runs along the picked edge
//! alone, as before. A sketch curve, or an edge with no smooth neighbours, runs as before with it
//! on too. The last release warns about the newer format and preserves the data it cannot read
//! when saving.
