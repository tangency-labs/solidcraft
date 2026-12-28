//! A joint's kind can be `symmetric` (`joint.kind`, the JointKind enum's snake_case name): side
//! A is a reference plane and side B is a face kept symmetric to it — B's z stays against A's
//! (the two face opposite ways across the reference) and B's origin stays `distance` off it,
//! free in the plane (`x`, `y`) and to turn about the normal (`angle`). A design without it has
//! only the thirteen kinds up to `line_on_plane`. The last release does not know the value: it
//! opens the design with a warning, leaves out the unreadable top-level section that holds the
//! joint, and keeps that section for the next save; it refuses only when a top-level record
//! list passes its ceiling. `cargo xtask lists` sorts this directory; one file per format
//! change.
