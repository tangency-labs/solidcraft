//! An Edit Face of a flat or round face may save `corners` in `made_on`: the places of the four
//! corners of the control net it was made on. solidcore starts such a net at another corner of the
//! face than scx does, and the edit names points by their index in the net. A design saved on
//! solidcore gets them as its file is read, from the file's own model cache (the body before the
//! edit and the edited face; `crate::saved_net_corners`), so there is no step over `document.json`
//! here. An edit made on scx has none, nor has one from a file without that model or a signed one:
//! its points are then taken by their index, as before.
//!
//! The last release opens a design with this change with a warning about the newer format, takes the
//! points by their index and keeps the rest.
