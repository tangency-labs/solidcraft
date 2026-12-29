//! Save how weld symbols look in the 3D view (W79): `symbol_look` on a weld's settings and
//! `weld_symbol_look` on the design (its default), each with `colour`, `line_width`, `font` and
//! `font_size`, every part optional. A weld or design with the view's own look saves neither, and
//! older designs have none: their symbols keep the view's look. The last release warns about the
//! newer format number, opens what it can read and keeps the rest.
