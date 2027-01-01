//! A construction point projected onto a face saves as a `construction_point` whose `def` is
//! `on_face` (#36619): the `point` that is projected, the `face` (named as other face picks are),
//! `along_normal` where it goes along the normal of the point's sketch and not to the nearest place,
//! and the place chosen among several as `crossing`, in the form of the other points' crossings; a
//! place at the nearest of the face has a zero `along`, and its `own` says where it is across the
//! face's surface. A construction axis square to a face can now
//! have a freeform face, which is saved as before. An older design has none of these and builds the
//! same. The last release opens a design that has such a point with a newer-format warning, keeps
//! the point on the timeline as a feature it cannot read, and saves it back as it came; what is
//! built on the point fails there, and so does an axis square to a freeform face.
