//! A loop that one piece of a spline makes alone, from a corner back to it, is two walls that meet at the
//! corner, not one that meets itself there (#45052). What an older design has on the one wall (a colour,
//! an open Shell, a projected rim) knows it by a name two walls don't have, so a sketch of an older design
//! with a spline of one piece is marked `one_wall_loops`, and keeps the wall as 0.78.0 made it. Not
//! marked is a sketch where no such spline closes or crosses itself, nor can once it is solved, and one
//! whose design names the flat strips 0.77.0 and older made of a loop drawn clockwise (`F2:side:s1#1`):
//! that wall never was one, and with two walls a round on its corner is found again.
//! Sketches added later have no mark. The last release opens a design with this change with a warning
//! about the newer format, ignores the mark and makes one wall.
