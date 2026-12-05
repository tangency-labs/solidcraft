//! A design can hold a `lattice` feature (#18155): a strut lattice or a network gyroid filling a
//! box, saved as its plain numbers (`solidcraft_feature_lattice::LatticeSpec`: what fills the box,
//! the box's corners and the tolerance) and rebuilt as a mesh body when the design opens. Older
//! designs have no such feature, so nothing in them is rewritten. The last release opens a design
//! that has one with a warning about the newer format, keeps the feature as raw data it cannot
//! read, and saves it back as it was (`crates/doc/src/newer_file.rs`).
