//! Save the part of its path a weld covers (From/To): `extent`, its start in millimetres from the
//! path's start and its length. A weld along its whole path saves no `extent`, and older designs
//! have none: their welds run the whole path, as before. The last release warns about the newer
//! format and preserves the weld data it cannot read when saving.
