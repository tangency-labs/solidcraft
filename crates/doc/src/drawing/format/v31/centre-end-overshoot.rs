//! A drawing's centre mark can save `end_overshoot_mm`: how far each of its four arms runs past the
//! hole on paper, by the sheet's +x, +y, -x and -y arm. A centre line can save it for its two ends,
//! past `a` and past `b`. Dragging an end on the sheet sets them. The field is saved only when the
//! ends differ; otherwise `overshoot_mm` alone is saved, as before. An older drawing has no such
//! field, and nothing in it is rewritten. The last release (v0.64.0) warns about the newer drawing
//! format, opens what it can read and keeps each mark or line that has the field as it was saved,
//! through a save, without drawing it (`crates/doc/src/newer_file.rs`, `drawing/newer.rs`); marks
//! and lines with even ends read and draw there as usual.
