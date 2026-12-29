//! A `thicken` feature saves `creases_meet`, only when true, which new ones are: where two flat faces
//! of the sheet turn by less than half a degree beside another sheet, their offsets share the edge
//! they meet in, so a Fillet runs over it (#43010). Older designs need no transformation: without the
//! field the edge stays where it was, so a later feature that picked it still finds it. The last
//! release warns about the newer format, leaves the edge where it did and keeps the field it cannot
//! read when saving.
