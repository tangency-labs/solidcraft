//! Component links save two values on each entry of `inherited`: `massless`, whether the source
//! design left the body out of the mass (`body.mass`) when the link last read it, and
//! `mass_set_here`, saved only when true, whether `body.mass` set the body in this design. A link
//! leaves the body out as its design does, and a choice made in the assembly stays through Update
//! Links, also one that was the same as the design's.
//!
//! Older designs omit both: their links keep the mass they had until the source is read again. A
//! body left out in such a design was left out there by hand and stays so. Update Links reads the
//! source even when the file has not changed; opening does it only for a link whose properties hold
//! expressions still to be worked out. The last release warns about the newer format, opens the
//! design with the same bodies left out (`massless_bodies`), and keeps both values as unknown
//! fields (`crates/doc/src/newer_file.rs`).
