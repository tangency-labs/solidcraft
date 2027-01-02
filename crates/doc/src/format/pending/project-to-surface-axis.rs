//! A curve projected onto a face (`LinkSource::OnSurface`) can be projected parallel to an axis of
//! the design (#44205): `direction: "x"`, `"y"` or `"z"`, each point of the curve moving along that
//! axis to the face. Older designs need no transformation: a projection without the value saves as
//! before, along the sketch's normal, the curve's sketch's or the face's. The last release opens a
//! design saved by this build with a warning about its newer format number; it cannot read the
//! three new values, and keeps what it can't read as `crates/doc/src/newer_file.rs` describes.
