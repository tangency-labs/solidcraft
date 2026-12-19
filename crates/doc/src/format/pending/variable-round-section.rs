//! A variable or spline fillet built square to its edge saves `section: "square_to_edge"` in its
//! style: the radius along the edge is the circle's in the plane square to the edge, not the
//! rolling ball's. A fillet saved before has none and keeps the rolling ball, as does one saved
//! without the option. The last release opens a design saved by this build with a warning about
//! its newer format number, ignores `section`, and builds that fillet as the rolling ball.
