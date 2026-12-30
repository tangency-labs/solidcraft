//! A drawing's note anchored on an edge can save `"nearest": true` (#44663): its leader ends at the
//! point of the edge its view shows nearest the text, worked out again as the text, the view or the
//! model changes. `drawing.note.add` with `at_edge: nearest` sets it; without it the leader ends on
//! the edge's middle, or at the saved `along`, as in every older drawing, so nothing in them is
//! rewritten. The last release does not know the key: it opens a drawing that has it with a warning
//! about the newer format, and keeps each note that has it as saved, through a save, without
//! drawing it.
