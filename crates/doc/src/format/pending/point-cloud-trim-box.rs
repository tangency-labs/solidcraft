//! A point cloud saves its trim box (#8809) as `trim: {min: [x, y, z], max: [x, y, z]}` in its own
//! placement: only what lies inside the box is shown, and the points themselves are kept. A
//! cloud saved without one, as every older design's is, has no box and shows all its points. The
//! last release warns about the newer format number, opens the design, shows the whole cloud and
//! keeps the box it could not read when it saves.
