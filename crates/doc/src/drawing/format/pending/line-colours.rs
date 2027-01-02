//! A drawing may save `"line_colours"` (#33220): a colour, as three sRGB bytes, for any of its layers
//! of lines (`visible`, `hidden`, `tangent`, `centre`, `dimension`, `section_line`, `hatching`,
//! `section_outline`, `sketch`) and for what else its sheets draw: `thread` (threads' thin lines),
//! `reference` (reference parts), `notes` (notes, balloons, revision tags), `text` (annotations' words),
//! `symbol` (welds, feature control frames, placed symbols), `sketch_fill`, `title_block` (the borders
//! and title block) and `table`. The sheet page shows them, and so does a file that shows each kind
//! of line in its colour. Older drawings have no such key and look exactly as before, so nothing in
//! them is rewritten.
//!
//! The last release does not know the key: it opens a drawing that has it with a warning about the
//! newer format, keeps it through a save, and draws the lines in the colours it always did.
