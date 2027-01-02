//! Save with each click of a fillet how long its joint was then: `long`, mm, one more field of a pick's `from_edges` in `line`. A
//! bearer joined into another part takes that part's other bearers no weld: of the joint's stretches there only those within that
//! length are the weld's. Older designs have none: their welds go on over the whole part joined, as before. The last release warns
//! about the newer format and preserves the weld data it cannot read when saving.
