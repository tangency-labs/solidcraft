//! A drawing, and each of its sheets, may save `"line_weights"` (#25625): a width in millimetres
//! (0.05 to 2.11) for any of its layers of lines (`visible`, `hidden`, `tangent`, `centre`,
//! `dimension`, `section_line`, `hatching`, `section_outline`, `sketch`), drawn instead of the line group's width. A
//! sheet's weights are over the drawing's, layer by layer. A sheet sketch may also save `"weights"`:
//! `line` (a layer's name or a width) for the whole sketch, and `curves`, each curve's own by its id.
//! Older drawings have none of these keys and draw exactly as before, so nothing in them is
//! rewritten.
//!
//! The last release does not know the keys, and opens a drawing that has them with a warning about
//! the newer format. The drawing's own `line_weights` is kept through a save, and its lines drawn in
//! the line group's widths. A sheet or a sheet sketch with weights of its own is a record that release
//! can't read: it sets that record aside (kept through a save, not shown), with whatever stands on
//! that sheet or depends on it, and a drawing whose every sheet has weights of its own has no sheet
//! left to show, so it isn't opened there.
