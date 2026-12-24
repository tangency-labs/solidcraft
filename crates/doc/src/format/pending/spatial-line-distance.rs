//! 3D sketch dimensions add `line_distance` (`WireConstraintKind`, #32688): the distance of a
//! 3D point from a straight line (drawn in 3D, an included model edge, or a 2D line). It is saved
//! in `wire_constraints` only when used; older designs have no such entries and need no migration
//! step.
//!
//! The last release opens a design that has it with the newer-file warning (`newer_file`) and
//! keeps what it cannot read when saving.
