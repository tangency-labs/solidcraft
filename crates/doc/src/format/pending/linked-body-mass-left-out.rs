//! Component links save `massless` on each entry of `inherited`: whether the source design left the
//! body out of the mass (`body.mass`) when the link last read it. A link leaves the body out as its
//! design does, and a choice made in the assembly stays through Update Links.
//!
//! Older designs omit it: their links keep the mass they had until the source is read again. Update
//! Links does that even when the file has not changed; opening does it only for a link whose
//! properties hold expressions still to be worked out. The last release warns about the newer
//! format, opens the design with the same bodies left out (`massless_bodies`), and keeps `massless`
//! as an unknown field (`crates/doc/src/newer_file.rs`).
