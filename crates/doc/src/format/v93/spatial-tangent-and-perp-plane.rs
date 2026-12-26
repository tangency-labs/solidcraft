//! 3D sketch constraints add `perpendicular_to_plane`, `tangent_curve` and
//! `tangent_to_plane` (`WireConstraintKind`, #25294): a drawn 3D line perpendicular to an origin
//! plane, construction plane or planar face, and a drawn 3D line, arc or control-point spline
//! tangent to a 2D curve, an included model edge, another 3D curve or a plane. They are saved in
//! `wire_constraints` only when used; older designs have no such entries and need no migration
//! step.
//!
//! The last release opens a design that has them with the newer-file warning (`newer_file`) and
//! keeps what it cannot read when saving.
