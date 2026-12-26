//! A 3D sketch's `equal` constraint (`WireConstraintKind`, #32687) may name a 2D line, circle or
//! arc of the sketch, or an included model edge, as one of its two curves. The other is a drawn 3D
//! line or arc, which takes its length or radius. Older designs name two drawn 3D curves and need
//! no migration step.
//!
//! The last release opens a design that has one with the newer-file warning (`newer_file`), but
//! drops that Equal, as it does any 3D constraint that does not check out. Saved there, the design
//! no longer has it; the curves stay as they were.
