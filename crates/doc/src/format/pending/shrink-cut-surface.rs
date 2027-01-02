//! Trim, Extend and Split Face save `shrink_surface`: each face cut along parameter lines of its
//! B-spline surface gets a surface of its own, the same points over the face alone (#36722). A cut
//! face with a hole, with an edge that follows no parameter line within its tolerance, or with a
//! whole turn of a surface on periodic knots, keeps the whole surface, and the feature says so; a
//! face the feature did not cut keeps what it had. Saved only when it is asked for. An older design
//! has no such field and keeps the whole surface under the face, as it was saved, so a later Extend
//! or Untrim finds what it found before; nothing is rewritten. The last release warns about the
//! newer format number, opens what it can read and keeps the rest: it ignores `shrink_surface` and
//! keeps the whole surface under the face. The faces are the same there, and a later step that
//! reads the surface past them is not: an Untrim brings the part cut away back, and an Extend
//! continues the larger surface, so the design can come out another shape.
