//! A dimension's corner can say which end of its first named edge it is (`end_of_first`: `start`
//! or `end`), for a corner whose two named edges meet at both of their ends, as the two halves of a
//! hole's rim do when its vertices have no other edge. Written only when the corner was picked as a
//! point that its edges alone would leave ambiguous. An older drawing has none, and such a corner
//! of it still reads ambiguous, as it did. A drawing saved while this was a flag (`true`: the end
//! the first edge runs to) reads `true` as `end`. The last release warns about the newer format number,
//! opens what it can read and keeps the rest.
