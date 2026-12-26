//! A Patch of planar 3D sketch loops also saves which side of each of its curves a loop lies on
//! (`sides` in `loops_3d`, with the plane normal `facing` that left and right are seen against, and
//! `shared` where another loop had the same curves),
//! unless the loop runs along the whole of its curves: two circles that cross make a lens and two
//! crescents of the same curves, listed by size, so a changed distance or a hole drawn in one gave the patch
//! another (#39730). A design saved before has no sides: its patches go by the curves and the order,
//! or by the index, as before, until the patch is picked again. The last release warns about the
//! newer format number, opens the design, goes by the index and keeps what it can't read when it saves.
