//! A Fillet, Chamfer or Dogbone saves the shape of each picked edge beside where it was
//! (`edge_refs[i].shape`): the two ends of a straight edge, up to 33 points along a curved one, in the
//! frame of the picks. It is only drawn, where the edge was, once an earlier change has removed the
//! edge; no edge is found and nothing is built by it. An older design has none until its edges are
//! picked again: it builds as it did, and a short line marks the way a lost straight edge ran. The
//! last release opens a design that has them with a newer-format warning, builds the same shapes
//! and keeps them when saving.
