//! Save a design's weld sequence (#24180 W55): `weld_sequence`, the ids of its welds in the order
//! they are made, first made first; saved only when set. Older designs have none, and nothing
//! changes for them; an id whose weld is gone is skipped. The last release warns about the newer
//! format and keeps the field it cannot read when saving.
