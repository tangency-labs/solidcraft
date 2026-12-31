//! 3D sketch constraints add `symmetric` (`WireConstraintKind`, #32686): two points held mirror
//! images of each other across an origin plane, a construction plane or a planar face. It is
//! saved in `wire_constraints` only when used; older designs have no such entries and need no
//! migration step.
//!
//! The last release opens a design that has it with the newer-file warning (`newer_file`) and
//! keeps what it cannot read when saving.
