//! A sheet table can stand on a point of its sheet (#3874): `"place": {"on_point": {"on": {"table":
//! {"table": id, "corner": "top_right"}} | {"sketch_point": {"sketch": id, "point": "p3"}},
//! "corner": "bottom_right", "offset_mm": [x, y]}}`, the named corner of the table on a corner of
//! another table on its sheet or on a point of one of its sheet's own sketches, so it follows that
//! table as it grows and moves, and that point as its sketch changes. When the point goes (its table
//! or sketch deleted, or the point gone from the sketch), the table is set free where it stood, as
//! `{"at": [x, y]}`. Older drawings have no such place and open unchanged; nothing in them is
//! rewritten. The last release (v0.77.0) doesn't know `on_point`: it warns about the newer drawing
//! format number, opens the rest of the drawing, and sets aside each table placed on a point,
//! keeping it as it was saved through a save (`crates/doc/src/newer_file.rs`, `drawing/newer.rs`).
