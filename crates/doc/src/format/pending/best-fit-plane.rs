//! A construction plane saves `best_fit`: the plane nearest three or more picked `points`. Such a
//! point can be a `cloud_point`, a point of a point cloud: the cloud's id, where the point is in
//! the cloud's file (`at`, in the file's own units and up axis) and where it was last found in the
//! design (`seen`), which places the plane once the cloud no longer has the point.
//!
//! Older designs hold neither, and nothing in them changes. The last release warns about the newer
//! format, opens what it can read and keeps the plane it does not know
//! (`crates/doc/src/newer_file.rs`).
