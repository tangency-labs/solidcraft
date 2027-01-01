//! Surface Morph saves the names of the picked faces of its base and target surfaces in the feature's
//! `face_names`, after those of the faces it morphs (#38548). Each face is found again by its name when a
//! change before the feature moves it. A design saved before has no such names: each is the face at the
//! saved point, as before, until it is picked again or Edit Feature is confirmed with OK. It needs no
//! rewriting, as a JSON step has no model to name the faces in. The last release warns about the newer
//! format number and takes the faces at the points.
