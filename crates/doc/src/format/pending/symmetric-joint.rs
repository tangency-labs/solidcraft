//! A joint's kind can be `symmetric` (`joint.kind`, the JointKind enum's snake_case name): side
//! A is a reference plane and side B is a face kept symmetric to it — B's z stays against A's
//! (the two face opposite ways across the reference) and B's origin stays `distance` off it,
//! free in the plane (`x`, `y`) and to turn about the normal (`angle`). A design without it has
//! only the thirteen kinds up to `line_on_plane`. The last release does not know the value and
//! refuses to load the design with a format warning, as it does any field or enum value it does
//! not read; it keeps the file's bytes when it saves nothing. `cargo xtask lists` sorts this
//! directory; one file per format change.
