//! A saved cable route can be a flat cable (part of #32089): `section: {kind: "ribbon", width,
//! thickness}` on the route, in mm, and on each anchor that holds the ribbon's face its `normal`,
//! a unit direction in the anchor part's own frame. The Cable feature sweeps the ribbon's
//! rectangle along the route, twisting evenly between the anchors that hold its face, and Route
//! Check reports its edgewise bends and twist. Older designs need no transformation: a route
//! without `section` is round, of its `od`, as before. The last release warns about the newer
//! format number, opens what it can read and keeps the rest; it builds no Cable body for a ribbon
//! route, which has no `od`.
