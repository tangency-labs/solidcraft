//! A hole's, cylinder's or cone's reference can be the design's origin or one of its axes
//! (#33236): the reference saves `datum: "origin" | "x" | "y" | "z"` in place of its `edge`, and
//! `datum_frame` (a 4 x 4 matrix) when Move Features took the feature into a component placed
//! elsewhere, so the hole keeps its place in the world. A hole picked on the negative side of an
//! axis saves `negative_side: true`, which tells its side at a distance of 0. Older designs have no such reference and
//! read as before. The last release opens such a design with a warning; it can't read a feature
//! whose reference has no `edge`, so that feature waits there, says that a newer version saved it
//! and goes back into the file as it was. With an `edge` at the origin beside the `datum` it would
//! have built the hole from any edge that runs through the origin.
