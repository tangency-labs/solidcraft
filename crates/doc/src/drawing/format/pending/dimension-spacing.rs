//! A drawing can save its own dimension spacing (#32542): `"dimension_spacing": {"offset_mm": 14}`,
//! how far a new dimension's line sits from what it measures, on paper, when the command adding it
//! gives no offset or drag. It is saved only when it isn't the default, the 10 mm every new dimension
//! has always taken, so older drawings have none, place new dimensions as before, and nothing in them
//! is rewritten. A dimension keeps the offset it was placed with. The last release (v0.69.0) doesn't
//! know the field: it warns about the newer drawing format number, opens the drawing, places new
//! dimensions at 10 mm, and keeps the field as it was saved through a save
//! (`crates/doc/src/newer_file.rs`, `drawing/newer.rs`).
