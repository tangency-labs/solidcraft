//! An Include or Project link to a numbered edge saves `read_planes` when nothing in the history
//! turns a body (#37144): a digest of the planes of the link's sketch and of the sketches
//! extruded before it. While the design still gives that digest, a change of a sheet's
//! proportions leaves the link on its edge. An older design's links have none and are read by
//! their number, as they were. The last release warns about the newer format number, opens what
//! it can read and keeps the rest: it ignores `read_planes` and reads the number.
