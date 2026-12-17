//! A drawing's balloon can save `"tip"` (manual arrow tip position on paper, in millimetres from
//! its view's centre): dragging a balloon's arrow tip in the sheet view sets it via
//! `drawing.balloon.edit`, and setting it to `null` returns the arrow tip to its model edge.
//! Older drawings have no `"tip"` key and keep placing the arrow tip on the edge (`along` or its
//! middle), so nothing in them is rewritten. The last release does not know the key: it opens a
//! drawing that has it with a warning about the newer format, and keeps each balloon that has it
//! as saved, through a save, without drawing it.
