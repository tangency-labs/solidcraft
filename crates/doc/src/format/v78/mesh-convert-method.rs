//! Convert Mesh saves its `method`: `"reconstruct"` when the mesh's faces are painted into
//! groups, each fitted a plane, cylinder, cone, sphere or torus (crates/feature-mesh-fit/src/untessellator). The
//! standard method is not written, so a design that uses only it is saved as before, and an
//! older design (no `method`) converts as it did. The last release opens a design with a
//! Reconstruct conversion with a warning about the newer format and keeps what it cannot read
//! (`crates/doc/src/newer_file.rs`); it converts that mesh with the standard method.
