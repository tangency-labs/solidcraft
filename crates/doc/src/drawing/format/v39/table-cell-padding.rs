//! A table (a parts list or a revision table) can save the space between its cells' text and their
//! lines: `padding_horizontal_mm` and `padding_vertical_mm`, each only when it isn't 1 mm. A table
//! without them, in an older drawing, has the 1 mm it always had, so nothing is rewritten. The last
//! release warns about the newer format; it can't read a table that has either, opens the rest and
//! keeps the table's data.
