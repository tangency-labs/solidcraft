//! Include 3D Geometry now saves off-plane body vertices, sketch points, construction points
//! and the origin as 1-point linked 3D wires (`pts` of length 1, empty `fit`, non-empty `link`),
//! and off-plane faces as linked 3D boundary wires. Older designs contain no 1-point linked
//! wires and keep their existing drawn 1-point wires (`fit` of length 1) unchanged. The last
//! release opens a design saved with this change with a warning about the newer format and
//! keeps what it can read (`crates/doc/src/newer_file.rs`).
