//! An Offset Face that picks one piece of a split face, and not every piece, saves the piece that
//! goes by the face's own name as `<face>#[<face>]` in `face_names` (#19758): the part of a flange's
//! end beside a shorter neighbour, the face inside a ring groove of one round surface. The face's
//! own name alone left that piece to the saved point, which an edit can put on another piece. A
//! design saved before keeps the own name with its `piece_face_names` mark and is read as before,
//! so no step is needed. The last release warns about the newer format number, opens the design and
//! knows the name only as some piece of that face: it takes the piece at the saved point.
