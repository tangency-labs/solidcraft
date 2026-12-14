//! An `Intersect` link on a cone face can save `"section_lines"`: for each of its lines the curve's
//! id, the names of the faces beyond its two ends (`inner` is the one nearer the axis, `outer` the
//! other) and `side`, the direction in the sketch from the axis to the line. It is saved when the
//! link is made or picked again, never when the model changes, and left out when empty. A design
//! without it means what it meant: such a link is still lost once its face is in several pieces,
//! until it is picked again. A release that does not know the field warns about it, keeps it, and
//! loses the link on a face in several pieces as before.
