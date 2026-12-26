//! A construction point at an edge and a plane (Point At Edge And Plane) may save `other_side: true`:
//! where the edge crosses the plane at two points, as a round edge does, it takes the second one.
//! Older designs have no `other_side` and keep the points they had: an edge that crossed twice was
//! refused before, so no saved point changes place. Nothing is rewritten. The last release warns
//! about the newer format number, opens what it can read and keeps the rest.
