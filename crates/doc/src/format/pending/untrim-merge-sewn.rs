//! An Untrim (`SurfaceUntrim`) in place that restores the outer boundary can save `merge_sewn: true`
//! (#34054): a face sewn into a hole it takes away is merged into the untrimmed face where it lies on
//! its surface (a disc in the plane of the square it fills). New features that ask for both save it.
//! Older designs have no such field, so nothing in them is rewritten: they leave that face lying free
//! over the restored one, as they were saved, and a later feature that takes it out there still finds
//! it. An edit keeps the field as it is, unless it gives `merge_sewn`. With the outer boundary kept
//! nothing is saved: the last release refused to take such a hole away. The last release opens a
//! design that has the field with a warning about the newer format, leaves the face free, keeps the
//! field it cannot read and saves it back as it was (`crates/doc/src/newer_file.rs`).
