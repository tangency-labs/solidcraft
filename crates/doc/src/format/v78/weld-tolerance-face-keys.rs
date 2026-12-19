//! A weld's settings `tolerances` may also hold `convexity` and `concavity`: the user's own silent
//! band for a fillet's convex face height and the throat a concave face takes, in mm. A design
//! without them reads as before; nothing is rewritten. The last release opens such a design with
//! a warning about the newer format number and keeps what it cannot read
//! (`crates/doc/src/newer_file.rs`).
