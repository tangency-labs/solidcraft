//! An `Intersect` link on a cone or cylinder face can save `"section_lines"`: for each of its lines the curve's
//! id, the names of the faces beyond its two ends (`inner` is the one nearer the axis, on a
//! cylinder the one reached first going a quarter turn anticlockwise from `side`, and `outer` the
//! other), `side`, the direction in the sketch from the axis to the line, `beside` (the faces that
//! shared an edge with the face), `alone` (whether no other line of the face was on that side)
//! and `toward` (the direction from the `inner` end to the other). It is saved when the
//! link is made or picked again, never when the model changes, and left out when empty. A design
//! without it means what it meant: such a link is still lost once its face is in several pieces,
//! until it is picked again, and what holds an end of a cut line is matched as before. A release
//! that does not know the field warns about it, keeps it, loses the link on a face in several
//! pieces and matches the ends of a cut line by place, as before.
