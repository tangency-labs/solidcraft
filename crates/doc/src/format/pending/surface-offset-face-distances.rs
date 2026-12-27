//! A Surface Offset feature may save `face_distances` (#34044): one distance per point of its
//! `faces`, in their order, each face (with `chain`, each pick's whole chain) moved by its own;
//! `distance` is then the first of them. A feature given one distance (or the same expression for
//! every face) saves none, as before, so older designs need no transformation. The last release warns about the newer format
//! number; it can't read `face_distances`, so it keeps what it can't read and moves every face by
//! `distance`, the first face's.
//! With them, the feature also saves `distances_saved_with`: the `distance` and the `faces` they go
//! with, and in `settings` its `chain` and `corners` where they aren't a new feature's (each pick's
//! face alone, `extended`; one saved without `corners` says `apart`, as it builds), and as `sheet` its
//! `body`: the id of the feature that made that one and its place among that feature's bodies, then that
//! feature's component where it isn't the root, or its name where no feature made it. An older build
//! writes both back as they came, whatever it did to the feature; where its distance, faces, sheet or those
//! settings are not the same any more, this build drops the list with a warning, and every face
//! moves by `distance`, as that build showed. Where they are the same, the model that build saved
//! with the design (every face moved by `distance`) is not taken for the feature's, nor kept as the
//! saved body: the design is evaluated.
//! `inputs` beside them has the design's `units` and the parameter `names` of `face_distances`. A
//! release that changes the units leaves a distance it can't read as it was written: a list with one that is
//! another length in the new units (`1/4`, in inches and then in millimetres) is dropped in the same way. It
//! saves no names for them either: they get the ones in `names` back where nothing else has them. They are the
//! feature's last inputs, after the tolerance, so that the names that release does save stay right.
