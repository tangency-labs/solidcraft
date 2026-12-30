//! Save a moved edge (#15551): a `move_edge` feature with its `edges` (one point on the edge), its
//! `translate` along X, Y and Z, and the optional `body`. Older designs have none, and nothing
//! else in a design changes. The last release warns about the newer format, keeps the feature it
//! cannot read as it was when saving, and leaves the edge where it was.
