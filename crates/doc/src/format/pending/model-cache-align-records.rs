//! When a feature Pattern or Mirror follows a body Align, the model cache keeps Align's
//! motion and the bodies it moved in `moved` and marks `move_records` as 2 (#40529).
//! Designs whose copies need only Move records keep version 1.
//!
//! Older caches lack Align records. Affected designs rebuild from the unchanged timeline,
//! comparing the result with the saved bodies. No migration is needed. The last release
//! warns about the newer format, rebuilds from the timeline and preserves what it cannot read.
