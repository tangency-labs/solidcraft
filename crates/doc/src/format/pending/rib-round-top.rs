//! Rib and Web can save `"top_radius"`, the radius along the free top edges of their walls, or
//! `"top_full_round"`, a top rounded from side to side. Older designs have neither and keep sharp
//! tops. The last release opens a design that has one with a warning about the newer format number,
//! keeps the field it doesn't read and leaves the tops sharp. The optional model cache of such a
//! design uses its own format, so an older reader rebuilds instead of taking the round walls as
//! frozen bodies.
