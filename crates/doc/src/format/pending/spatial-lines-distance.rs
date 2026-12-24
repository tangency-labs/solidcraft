//! 3D sketch dimensions add `lines_distance` (`WireConstraintKind`, #32688): how far apart two
//! straight lines are, at least one of them drawn in 3D, the other possibly an included model edge
//! or a 2D line. The ids of both lines, whether they were parallel when it was made (`parallel`),
//! the side it was measured on (`reversed`) and the distance are saved in `wire_constraints`, only
//! when used; older designs have no such entries and need no migration step.
//!
//! The last release opens a design that has it with the newer-file warning (`newer_file`) and
//! keeps what it cannot read when saving.
