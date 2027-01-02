//! A revolve, surface revolve, coil or circular pattern that turns about a construction axis of
//! another component keeps the placement of its component the axis was picked in: `author_path`,
//! occurrence ids from the root, on `AxisRef::Construction` and `PatternKind::Circular` (#43496).
//! None is written for the first placement, nor for one that differs from it only above a component
//! that holds both the feature and the axis, nor by a Form Revolve. An older design has none and
//! keeps the shape it was saved with, about the axis as the first placement has it; no step is
//! needed. The last release warns about the newer format number, opens the design and turns about
//! the axis as the first placement has it.
