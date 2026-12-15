//! A solid loft's section can be a flat loop of a 3D sketch (#32026): the section saves
//! `profiles_3d`, the loop's index in the sketch's planar 3D loops, with `profiles` an empty
//! index list, and the loft runs through the loop's own curves in its own plane. A design saved
//! before has no such section, and a section without the field reads as it always did. The last
//! release opens a design with this change with a warning about the newer format, finds no
//! profile in such a section and refuses that loft ("each loft section must be one profile"),
//! and keeps the field it cannot read when saving.
