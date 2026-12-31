//! A Surface Chamfer by two sizes may save `reference`: `"first"` or `"second"`, the surface its
//! first distance is along at every seam (#32436). A design saved before has none and keeps
//! choosing the surface facing up most, so nothing in it is rewritten. The last release warns
//! about the newer format number, opens what it can read and keeps the rest: it does not read
//! `reference` and chooses by up, so there the two sizes can lie on the other surfaces, or the
//! chamfer is refused where that choice changes along a seam.
