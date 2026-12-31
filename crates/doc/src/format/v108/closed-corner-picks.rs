//! An edge flange saves `open_picks`, one flag for each of its `edges`, for edges picked since a
//! pick on an edge that a corner closes is refused: such an edge is refused so on every rebuild.
//! Absent, an edge is read as before, so an older design has no key, needs no rewrite and keeps
//! its flange where it was built, even on the other wall of a corner. The last release warns
//! about the newer format number and reads every edge as before.
