//! A Chamfer saves `corner`: how its chamfers close a corner where every edge meeting it is
//! chamfered (#14244). `chamfer` cuts the corner off with a flat face through the points where
//! the chamfers' edges cross; `mitre`, the default, runs the chamfer faces on until they meet in
//! a point, as every chamfer was built before the option. Only `chamfer` is written: an older
//! design has no `corner`, and its chamfers read as `mitre` and rebuild as they were. The last
//! release warns about the newer format number, opens what it can read and keeps the rest: it
//! ignores `corner` and mitres every corner.
