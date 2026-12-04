//! A dimension's corner can say which end of its two edges it is (`end_of_first`), for a corner whose
//! two named edges meet at both of their ends, as the two halves of a hole's rim do when its vertices
//! have no other edge: it is the end the first named edge runs to. Written only when true, and only
//! when the corner was picked as a point that its edges alone would leave ambiguous. An older
//! drawing has none, and such a corner of it still reads ambiguous, as it did. The last release
//! warns about the newer format number, opens what it can read and keeps the rest.
