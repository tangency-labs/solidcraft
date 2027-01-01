//! Nothing new is saved. A row of weld lengths runs on past a notch in its joint, where it used to keep to
//! the stretch picked, and beads are built from the weld's settings each time a design opens, so a weld
//! saved by an older build can come out with more beads. A design without this change that shows welds says
//! so once as it opens (`tell_rebuilt_welds` in `format.rs`; no step is needed), until it is saved again. The
//! last release opens a design with this change with a warning about the newer format number, and builds its
//! beads its own way.
