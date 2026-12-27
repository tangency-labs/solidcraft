//! An Intersection Curve (a sketch link `intersection`) may save `"past_edge": true`: its curve is
//! where the two bodies or faces would meet if each ran on past its edges, on its own surface. A
//! design saved before has no `past_edge`, and its curve stays where the two meet as they are. The
//! last release warns about the newer format number, opens what it can read and keeps the rest (it
//! reads such a curve as one without `past_edge`, so where the two stop short of each other the link
//! can't be made again there and keeps the curve it was saved with).
