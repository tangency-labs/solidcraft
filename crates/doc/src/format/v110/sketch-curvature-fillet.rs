//! A sketch may round a corner of two lines with a curvature-continuous fillet. It is saved as an
//! ordinary control point spline of degree 6 through its ends, whose fourth control point of seven
//! is the corner. Its weights are those of the round's section times the number the first one is: how
//! many times as far from the corner as an arc of its radius the round starts, which its `lead_in`
//! sets. Those weights are what says it is such a round, which the solver keeps in shape, and its
//! size is an ordinary `Radius` constraint on the spline (or `Equal` to another round). No older
//! design has one: a radius on a spline was refused, so nothing is rewritten. The last release opens a design that has one with a warning about the newer format and
//! keeps everything in it; it does not know a spline's radius, so that sketch reports an error there
//! (`needs a circle or arc`) and what is built from it does not rebuild.
