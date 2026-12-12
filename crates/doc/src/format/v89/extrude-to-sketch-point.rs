//! An extrude's To / From Object and a hole's To Object can be a point of a sketch (#29553):
//! `to_ref` / `from_ref` save `{"type": "sketch_point", "sketch", "point"}`, found again on each
//! evaluation so the end follows the point when the sketch changes. `to` / `from` still hold where
//! the point was, so the feature still reads as To / From Object. Older designs need no
//! transformation: without the reference the end stays at the point it was saved with. The last
//! release warns about the newer format number; it reads the reference but refuses it ("not
//! supported yet"), so the feature fails there instead of ending at the saved point.
