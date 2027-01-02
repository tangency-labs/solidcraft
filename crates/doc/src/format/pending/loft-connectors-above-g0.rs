//! Connectors on a loft whose ends are above `g0` (#33518) and, on a `surface_loft`, on closed
//! sections drawn in 3D sketches: a `loft` or `surface_loft` feature can hold `connectors` beside a
//! `continuity` of `g1`, `g2` or `g3`, or beside such sections. Every field is older; only holding
//! them together is new. Older designs need no transformation: no loft that builds has them
//! together, as every release before refused them, so their result is unchanged. The last release
//! warns about the newer format and keeps the fields when saving; it refuses such a loft when it
//! makes it again, until the connectors are removed or both ends are `g0`.
