//! A solid loft's section can be a flat loop of a 3D sketch (#32026): the section saves
//! `loop_3d`, the sorted ids of the curves of the loop's outline (which find it among the
//! sketch's planar 3D loops however they are numbered), with `profiles` an empty index list, and
//! the loft runs through the loop's own curves in its own plane. A design saved before has no
//! such section, and a section without the field reads as it always did. The last release opens
//! a design with this change with a warning about the newer format, finds no profile in such a
//! section and refuses that loft ("… has no closed profiles", or "each loft section must be one
//! profile" where the sketch has a profile of its own plane), and keeps the field it cannot read
//! when saving.
