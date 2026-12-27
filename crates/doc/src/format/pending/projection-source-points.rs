//! A sketch link that projects a spline of another sketch may carry `made_from` (#40082): the ids of
//! the points that spline had when the stored copy was made from it, in the order it ran through them,
//! and where the copy started and ended, or for a closed one where its second point and its last were.
//! Read again, the ids say whether the spline was reversed since. The stored copy itself mostly stays
//! as it was then. Only copies in the plane of the sketch carry it, 3D ones (Include 3D, a curve on a
//! face) don't. A sketch may carry `replaced`, how many times Replace Sketch put other points under its
//! ids. A link of an older design whose copy has as many points as its source gets the points its
//! source has as the design opens, as the last release reads such a copy start to start; for any other
//! copy the shape tells, and then the places of the ends. Nothing else is rewritten. The last release
//! warns about the newer format number and opens the design. It keeps both fields, also in a sketch it
//! stores again, but doesn't follow them: a copy whose source is reversed runs the other way there.
//! Where it stored a copy so, or a change of a parameter moved the copy there, those two places aren't
//! where `made_from` says, and this build doesn't go by it.
