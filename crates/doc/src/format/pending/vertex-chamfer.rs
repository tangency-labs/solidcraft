//! Save a vertex chamfer (#24590): a `vertex_chamfer` feature with its `vertices` (a point at
//! each corner cut off), `distance`, and the optional `distance2`, `distance3` and `body`.
//! Older designs have none, and nothing else in a design changes: an edge chamfer saves as it
//! did. The last release warns about the newer format, keeps the feature it cannot read as it
//! was when saving, and leaves its corners sharp.
