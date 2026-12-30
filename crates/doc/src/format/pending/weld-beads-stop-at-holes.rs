//! Nothing new is saved. A fillet weld's bead stops where a hole or a cutout leaves no room for its
//! leg, and beads are built from the weld's settings each time a design opens, so a weld saved by an
//! older build can come out in another size. A row of lengths also runs on past a notch in its joint now, so
//! it can have more beads. The design's list of changes says which build saved it: a
//! design without this one that shows welds says so once as it opens (`tell_rebuilt_welds` in
//! `format.rs`; no step is needed), until it is saved again. The last release opens a design with this
//! change with a warning about the newer format number, and builds its beads its own way.
