//! An Axis Through Cylinder (`AxisDef::ThroughFace`) picked on a modelled thread's helical edge,
//! flank or flat end saves `thread: true`: the axis is the thread's own, whatever edge or face the
//! picked name finds after an edit (#39062). It is left out for every other pick.
//!
//! An older design needs no step: such a pick was refused before, so none of its axes has it, and
//! they are found as before. The last release warns about the newer format number, reads the pick
//! without it and reports the axis as failed, as the pick has no axis of its own.
