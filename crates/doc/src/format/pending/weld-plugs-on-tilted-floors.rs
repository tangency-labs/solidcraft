//! Nothing new is saved. A plug weld is built over a part that lies tilted under its hole, where it used to
//! be refused, among other changes to how beads are built, and beads are built from the weld's settings when a
//! design saved without them opens. So a weld saved by an older build can come out otherwise. A design without this
//! change that shows welds says so once as it opens (`tell_rebuilt_welds` in `format.rs`; no step is needed),
//! until it is saved again. The last release opens a design with this change with a warning about the newer
//! format number, and builds its beads its own way.
