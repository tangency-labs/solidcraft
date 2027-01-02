//! Nothing new is saved. A weld picked over a hole in its joint is read beside the hole, so a weld saved
//! by an older build can come out in another size. A design without this one that shows welds says so once
//! as it opens (`tell_rebuilt_welds` in `format.rs`; no step is needed), until it is saved again. The last
//! release opens a design with this change with a warning about the newer format number, and builds its
//! beads its own way.
