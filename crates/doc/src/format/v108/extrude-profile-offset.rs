//! An Extrude saves `profile_offset` in its `extent` (#36512): how far every side of its profile is
//! moved before it is extruded, outwards when positive. Absent, the profile is extruded as it is
//! drawn, as in every design saved before, so an older design has no key and needs no rewrite. The
//! last release opens a design with this change with a warning about the newer format, extrudes the
//! drawn profile, and keeps the field it cannot read when saving.
