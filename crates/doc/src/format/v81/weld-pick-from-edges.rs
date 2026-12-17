//! Save where a weld's place (a spot's or stud's point, a seam's corner) sits on its flat face: a
//! face pick's `from_edges`, the persistent names of two straight edges of the face and the
//! place's distances in from each, so a face that slides in its own plane takes the place along
//! (T80). Older designs have none: their places get it the first time the weld follows its parts.
//! The last release warns about the newer format and preserves the weld data it cannot read when
//! saving.
