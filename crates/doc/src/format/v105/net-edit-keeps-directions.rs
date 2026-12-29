//! Rebuild Surface (`SurfaceRebuild`) and Edit Face (`EditFace`) save `keeps_directions: true`:
//! the edited face keeps its u, v, and sense. An edit without it, as every older design has,
//! hands a lofted sheet's face back with u and v swapped and its sense turned, and the steps
//! saved after it were made on that face, so nothing is rewritten and older designs rebuild as
//! before. The last release opens a design that has it with a warning about the newer format,
//! keeps the field it cannot read, and saves it back as it was (`crates/doc/src/newer_file.rs`);
//! rebuilding there, it reads the face the old way.
