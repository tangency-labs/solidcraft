//! A `SurfaceTspline` feature (T-spline Surface) may save `attached`, beside its `definition`: a
//! list of sides of the cage tied to a chain of another body's edges, each
//! `{"side": "s0"|"s1"|"t0"|"t1", "body": name, "edges": [[x, y, z], ...], "edge_names": [name, ...],
//! "order": "g0"|"g1"|"g2"}` with optional
//! `"pins": [{"edge": [x, y, z], "edge_name": name, "face": [x, y, z], "face_name": name}]` (an
//! edge with two faces whose continued face is chosen by hand; `face_name` is left out where the
//! face had no name). The edges are found on every rebuild by their persistent names, one per pick
//! in `edges`, as a fillet finds its edges; the points, in the feature's frame, are only where each
//! name is looked for first (they tell apart edges numbered between the same two faces), never a
//! stand-in for a lost name: a name that finds no edge fails the feature, asking for the side's
//! edges to be picked again. The kernel makes each side meet its chain at its order and fits the
//! cage again on every rebuild; the definition keeps the last fitted cage. Written only when a side
//! is attached, so a sheet without one saves exactly as before, and older designs, which have none,
//! are not rewritten. Releases 0.69.0 to 0.69.2 (format 97, `v97/surface-tspline.rs`) know T-spline
//! Surface but not `attached`: they warn about the newer format number, name the field, build the
//! saved definition as a plain sheet (the last fit, which no longer follows its edges) and keep
//! `attached` when saving. The next build that knows it fits the cage, edits made there included, to
//! the edges again.
