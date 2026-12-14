//! Sketch offsets are plain geometry (owner, 2026-12-13): the Offset tool saves no association,
//! and a sketch's next edit turns the associations an older Offset saved into ordinary curves
//! where they are. An offset a script asked to keep following its sources (`sketch.offset`'s
//! `linked`) saves `"linked": true` on its record in the sketch's `offsets`, `freeform_offsets` or
//! `freeform_chain_offsets`, which keeps it through later edits. It is left out when false, so
//! an older design's records read as unlinked, and nothing is rewritten as it opens. The last
//! release ignores the field and keeps such an offset linked, as it keeps every offset.
