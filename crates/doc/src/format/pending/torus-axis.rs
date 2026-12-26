//! A torus feature (`Torus`) takes an `axis`, what its ring goes round, as a cylinder's: three
//! unitless expressions. Moving or pasting a torus into a turned component sets it, so the torus
//! keeps its place. It defaults to Z and is left out then, so older designs read unchanged. The
//! last release opens a design that has one with a warning about the newer format, builds the
//! torus along Z, and keeps the field it cannot read, writing it back when the design is saved.
//! No rewrite step.
