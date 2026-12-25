//! A sheet table can stand on its sheet's title block (#3874): `"place": {"on_title_block":
//! {"point": "top_right" | "bottom_left", "corner": "bottom_right", "offset_mm": [x, y]}}`, the
//! named corner of the table on that corner of the block, so it stays on the block as it grows and
//! as the block moves with the paper. Every key is optional (`top_right`, `bottom_right`, no offset).
//! On a sheet without a block it is anchored to that corner of the drawing space instead. A new
//! parts list now stands on the block's top right, above any table already there; a new table of
//! another kind keeps its old default. Older drawings have no such place and open unchanged;
//! nothing in them is rewritten. The last release (v0.69.0) doesn't know `on_title_block`: it warns
//! about the newer drawing format number, opens the rest of the drawing, and sets aside each table
//! placed on its title block, keeping it as it was saved through a save (`crates/doc/src/newer_file.rs`,
//! `drawing/newer.rs`).
