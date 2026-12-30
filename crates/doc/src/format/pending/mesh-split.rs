//! A `mesh_split` feature parts a mesh body into its separate pieces: it saves the `body` it splits,
//! and the names of the bodies it made as every feature does. Older designs have none and need no
//! rewrite. The last release warns about the newer format number, keeps the feature without
//! building it, and shows the mesh body whole.
