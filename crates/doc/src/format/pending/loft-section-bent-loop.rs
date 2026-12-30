//! A solid loft's section can be a loop of a 3D sketch that is not flat (#32026): `loop_3d` holds
//! the sorted ids of the loop's curves, as a flat loop's section does, and where they bound no
//! flat loop of the sketch the loft runs through the curves where they are, with a smooth face over
//! the loop at an end. No field is new and nothing is rewritten: a design saved before with such ids
//! (a flat loop bent afterwards) held a loft that failed, and builds it now, unless closed curves
//! lie inside the loop (a hole while it was flat), at any height, or the face over an end would run
//! far past its loop, which keep it refused. The last release opens a design with this change with a warning about the newer format, says of such a
//! loft that its sketch "has no flat 3D loop through the curves … any more", and keeps the section
//! when saving.
