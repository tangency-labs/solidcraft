//! An edge flange saves `setback_from`, one value for each of its `edges` picked since: where its
//! set-backs are measured from when an earlier flange stands on part of the same edge
//! (`whole_edge` or `free_part`, #46502). Such a flange takes the part of the edge that is free.
//! Absent, or `as_saved`, the edge is read as before, so an older design has no key, needs no
//! rewrite and keeps its flange where it was built, even one that runs into the other flange. The
//! last release warns about the newer format number, opens the design and reads every edge as
//! before, so a second flange it could not build it still refuses there; it keeps the value.
