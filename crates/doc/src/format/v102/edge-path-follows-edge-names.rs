//! A Sweep, Surface Sweep or Pipe along the edges of a body (`path_body` and `path_edges`) saves
//! the persistent name of each edge in the feature's `edge_names`, as a Fillet does, and finds
//! each edge by that name when the design is built again: an edge an earlier feature moved, even
//! further than a picked point reaches, is still the edge the path follows (#35212). An older
//! design has no names and reads the points as it was built. The last release opens a design that
//! has them with a newer-format warning, reads the points alone and keeps the names when saving.
