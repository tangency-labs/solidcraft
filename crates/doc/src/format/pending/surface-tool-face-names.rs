//! Surface Trim, Split Face and Surface Extend up to a face save the name of the picked tool face in the
//! feature's `face_names`, as Split Body does (#38548): the name of Split Face's tool comes after those of
//! the faces it splits. The face is found again by that name when a change before the feature moves it.
//! A design saved before has no such name: its tool face is the one at the saved point, as before, until
//! the face is picked again. It needs no rewriting, as a JSON step has no model to name the face in. The
//! last release warns about the newer format number and takes the face at the point.
