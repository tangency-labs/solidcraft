//! A `chamfer` feature can save `edge_flips`: one flag per picked edge (in the order of `edges`),
//! swapping that edge's first face for two-distance and distance-and-angle chamfers. Older designs
//! have no `edge_flips` field and default to an empty list, which applies the feature-wide `flip`
//! to every picked edge as before. The last release opens a design that carries `edge_flips` with
//! a newer-format warning, reads what it understands and keeps the rest.
