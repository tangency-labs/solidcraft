//! A Surface Offset feature may save `face_distances` (#34044): one distance per point of its
//! `faces`, in their order, each face (with `chain`, each pick's whole chain) moved by its own;
//! `distance` is then the first of them. A feature given one distance (or the same expression for
//! every face) saves none, as before, so older designs need no transformation. The last release warns about the newer format
//! number; it can't read `face_distances`, so it keeps what it can't read and moves every face by
//! `distance`, the first face's.
