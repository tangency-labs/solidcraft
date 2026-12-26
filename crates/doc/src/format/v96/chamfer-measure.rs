//! A Chamfer saves `measure`: `exact` (what a new chamfer gets: at a knife edge, where two faces
//! are tangent along the edge and fold back on each other, each distance is the straight line
//! from the edge to its foot on its face, as on any other edge) or `as_before` (at a knife edge,
//! equal distances only, the chord between the contacts of the ball of radius the distance, how
//! chamfers were built before). Every save writes it, whatever its value, so each saved design
//! states its own choice. An older design has none, and its chamfers read as `as_before` and
//! rebuild as they were. The last release warns about the newer format number, opens what it can
//! read and keeps the rest: it ignores `measure` and builds every knife edge by the ball.
