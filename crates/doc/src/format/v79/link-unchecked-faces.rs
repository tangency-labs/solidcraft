//! A native link's import record (`RecordBody`) may name the faces built with Certify geometry
//! off (`unchecked_faces`, indices in that body's face order). An older design has no such field
//! and those faces stay unnamed. A design with the field opens in the last release with a warning
//! about the newer format number and keeps what it can read (`crates/doc/src/newer_file.rs`).
