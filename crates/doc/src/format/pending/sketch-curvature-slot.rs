//! A straight slot's round ends may meet its sides with a lead-in on both sides of their arc, so that
//! the curvature does not jump. A lead-in is saved as an ordinary control point spline of degree 6
//! from the side to the arc, whose weights (half of a square corner's curvature-continuous round,
//! times the number the first one is, how far out it starts) say what it is. The solver keeps such a
//! spline in shape between its two ends; ordinary `Tangent` and `Smooth` constraints hold it to the
//! side and the arc. No older design has one, so nothing is rewritten. 0.72.1 opens a design that has
//! one with a warning about the newer format and draws the sketch as it was saved, but there the
//! spline's inner points are free, so changing the slot's size can put the lead-ins out of shape, and
//! a body extruded from it is rebuilt with flat strips for the lead-ins' walls.
