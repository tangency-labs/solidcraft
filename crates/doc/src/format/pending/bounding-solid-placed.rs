//! A `bounding_solid` feature can carry `placed: true` (absent when false): its box is around the
//! bodies where their parts stand, seen from the feature's component, and it can name a further
//! placement's body (`Block (Part:2)`). `solid.bounding_solid` writes it for every new box around
//! bodies. An older design has none, and its box stays around the bodies as their own components
//! have them, where it was before: a design someone has built on does not change by being opened.
//! An edit that picks other bodies makes the box a new one, with `placed`. No step is needed. The
//! last release warns about the newer format, keeps the field when saving and builds the box as an
//! older design's.
