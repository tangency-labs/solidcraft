//! A clearance hole's record can save a bolt `"size"` that is a text parameter or words expression
//! (`"screw"`, #36051) instead of a size the ISO 273 table lists, with `"table_diameter"`, the
//! hole's `diameter` text the table gave: while the hole's `diameter` is still that text, it is
//! drilled at the table's size for what the parameter comes to on every rebuild. A size written
//! out (`"M4"`) is a record only, as before. An older design has only written sizes and needs no
//! step. The last release reads the record as a record only: it drills such a hole at its saved
//! `diameter`, the size the parameter came to when the hole was made, and its Edit Hole reopens it
//! from its numbers.
