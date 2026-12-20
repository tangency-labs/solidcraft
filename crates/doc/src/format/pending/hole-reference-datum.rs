//! A hole's, cylinder's or cone's reference can be the design's origin or one of its axes
//! (#33236): the reference saves `datum: "origin" | "x" | "y" | "z"` beside its point, which is
//! then the origin, and `datum_frame` (a 4 x 4 matrix) when Move Features took the feature into
//! a component placed elsewhere, so the hole keeps its place in the world. Older designs have
//! no such reference and read as before. The last release asks for an update instead of meeting
//! such a design: it would read the reference as an edge at the origin, so a hole placed from an
//! axis or the origin would fail to place there, or follow an edge that happens to run through
//! the origin.
