//! 3D sketch dimensions add `line_distance` (`WireConstraintKind`, #32688): the distance of a
//! point (3D, an included model point, or 2D) from a straight line (drawn in 3D, an included model
//! edge, or 2D), at least one of them drawn in 3D. The point, the line's id and the distance are
//! saved in `wire_constraints`, only when used; older designs have no such entries and need no
//! migration step.
//!
//! The last release opens a design that has it with the newer-file warning (`newer_file`) and
//! keeps what it cannot read when saving.
