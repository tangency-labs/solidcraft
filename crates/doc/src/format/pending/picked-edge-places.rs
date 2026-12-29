//! A Patch, Boundary Surface or Surface Extend along picked edges saves, beside the name of each edge
//! (`edge_names`), where the edge was when it was picked: `edge_refs`, the direction it ran in and
//! the box of its body, as a Fillet does. They only tell whether the edge the name finds is still the
//! one picked, which the feature then says (#37158); they choose no edge. An older design has none, builds
//! as it did, and is judged once an edge is picked again. The last release opens a design that has
//! them with a newer-format warning, builds the same shapes and keeps the places when saving; when it
//! picks an edge again it renews the name and leaves the old place.
