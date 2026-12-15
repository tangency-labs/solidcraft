//! Save which way a curve projected onto a surface was projected (#6994): a sketch link of type
//! `on_surface` may carry `direction: "curve"`, projected along the normal of the sketch the curve
//! is drawn in. Without the field the link is projected along the normal of the sketch that holds
//! it, as every older design means, and that default is not saved, so designs that do not use the
//! new choice save as before. Nothing is rewritten. The last release warns about the newer format
//! number and opens the design; it reads such a link as projected along the holding sketch's
//! normal, which can give other curves or none (the link then fails as on that release), and
//! keeps what it can't read as `crates/doc/src/newer_file.rs` describes.
