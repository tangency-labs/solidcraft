//! 3D sketch dimensions add `diameter` and `arc_length` (`WireConstraintKind`, #32688): the
//! diameter of a drawn 3D arc, and its length along the curve. They are saved in
//! `wire_constraints` only when used; older designs have no such entries and need no migration
//! step.
//!
//! The last release opens a design that has them with the newer-file warning (`newer_file`) and
//! keeps what it cannot read when saving.
