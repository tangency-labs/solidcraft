//! A joint may save `reverse: true`: a revolute joint then turns its part the other way round for
//! the same value (#33564). A design from before it has none and turns as it did; no step is
//! needed. The last release opens a design with it with a warning about the newer format, turns
//! the part the usual way, so at a value other than 0 it stands on the other side, and keeps the
//! mark.
