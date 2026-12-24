//! A Surface Chamfer by two distances, or a distance and an angle, saves `up` (#38421): the design's
//! +Z when it was made, in the frame of the surface the two are cut in, when that surface's part is
//! tilted. Its first distance goes along the surface facing up most that way, and where both face up
//! alike along the one picked first. A chamfer made in a part that is not tilted saves none until its
//! steps are moved or pasted into a tilted one; one that has it keeps it. Designs saved before it have
//! no `up` and choose by that frame's own +Z, as they did, so their distances stay where they were.
//! They need no rewriting. The last release warns about the newer format number, keeps the field it
//! can't read and chooses by the frame's own +Z: in a tilted part the two distances can be the other
//! way round there. Nor does it turn the field: where it moves the surfaces into a part tilted another
//! way, `up` stays as it was, and this version then chooses by the wrong direction until one of the
//! surfaces is picked at another point.
