//! A construction reference can be the centre of a flat face's area: `{"type": "snap", "kind":
//! "face_centre"}` on the face, found again on each evaluation, so a plane, axis or point made there
//! follows the face. Older designs saved the centre as fixed coordinates (`{"type": "point"}`), with
//! nothing that says which face it was: they need no step and stay where they are until the point is
//! picked again. The last release warns about the newer format number, shows a feature with such a
//! reference as one it can't read, and keeps it on save.
