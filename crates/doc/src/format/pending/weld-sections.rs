//! Save the lengths of a weld's intermittent row set on their own: `sections`, each a `number`
//! in the row (1 the first from the weld's start), with an optional `start` (mm from the path's
//! start), `length`, `ends` and `last_end`, `other_side` for a fillet's other side, and `skip`
//! for a length left out. A weld with no such lengths saves no `sections`, and older designs have
//! none: the row is laid as before. The last release warns about the newer format and preserves
//! the weld data it cannot read when saving.
