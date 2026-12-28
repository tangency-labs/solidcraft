//! Save the side of the sheet a butt weld in the cutout of a corner between bends lies on (with full
//! penetration, that it was clicked on): `corner_sides`, for each pick `inside`, `outside` or, where it tells neither, `middle`, and an empty
//! text for a pick on no such corner. Every other weld saves none, and older designs have none: the side is read
//! from where the picks' points are, as before, until the weld is edited. The last release refuses the unknown
//! field, warns about the newer format and preserves the weld data it cannot read when saving.
