//! An Emboss saves its Direction when it has one (`direction`: `normal_to_sketch`, each profile
//! pushed straight along the sketch's normal, or `normal_to_face`, the profiles laid on the target
//! face keeping their size and raised along its normal), its Stop at face edge flag
//! (`stop_at_edge`: trimmed at the edge of the target face) only when it is set, and its extra
//! Target Faces (`more_faces`: points on more faces of the target body, in the same frame as
//! `face`'s and named after it), only when there are some. An older design has no Direction, no
//! stop and one face, and builds the emboss it always built. The last release warns about the
//! newer format, opens the design and builds such an Emboss as it always did, without the stop,
//! on its first face only, keeping the unknown fields when it saves.
//! The Emboss dialog always saves a Direction, so a design with a new dialog Emboss is in the
//! newer format; the last release builds a `normal_to_sketch` one on a cylinder wall as it always
//! built that Emboss (the wrap for a sketch touching the wall), not pushed along the sketch.
