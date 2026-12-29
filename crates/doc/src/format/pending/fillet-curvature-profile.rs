//! A curvature-continuous fillet (`"type": "curvature"`) or surface fillet saves its `profile` when
//! it has the `lead_in` one: through the middle of a circular fillet of the radius, its curvature
//! climbing from the faces on either side to one peak there. With it goes `lead_in`, an expression
//! for how long the lead-in is over the usual one's length, when it is not left at that (1). A
//! fillet without `profile`, as every older design has, keeps the equal-area profile it was built
//! with, so nothing is rewritten and older designs rebuild as before. The last release opens a
//! design that has either field with a warning about the newer format, keeps what it cannot read,
//! and saves it back as it was (`crates/doc/src/newer_file.rs`); rebuilding there, it builds the
//! equal-area profile at the same radius.
