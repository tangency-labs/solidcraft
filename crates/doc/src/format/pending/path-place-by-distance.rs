//! A construction point or plane along a path saves `by_distance` when its `t` is a length from the
//! path's start instead of a fraction of the path, a plane there saves `with_curve` when it turns
//! with the path's curve (x towards the centre of curvature), and an axis along a path's tangent
//! is a new kind of construction axis, `along_path` (#36618). An older design has none of them: it
//! keeps its fraction, its plane's axes and its place. No step is needed. The last release warns
//! about the newer format, opens what it can read and keeps the rest: it reads a distance as a
//! fraction, so it refuses one with a unit or past 1 and takes a bare number up to 1 as that
//! fraction, gives a plane that turns with the curve the axes of any plane square to the path, and
//! cannot build an axis along a tangent.
