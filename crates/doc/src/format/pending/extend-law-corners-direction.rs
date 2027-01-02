//! A `SurfaceExtend` in Angle mode (saved as `law`) can round the sharp corners of its edges
//! (`corners`: `round`) and run its strips along a fixed direction instead of at an angle to the
//! surface (`direction`, kept in the frame its edges are), and its edges can form several chains,
//! each with a strip of its own (#34043). Older designs have neither key, and every Angle
//! extension in them that builds has one chain of edges (several were refused), so nothing in
//! them is rewritten and each builds as before. The last release opens a design that has them
//! with a warning about the newer format, keeps the keys as raw data it cannot read, and saves
//! them back as they were (`crates/doc/src/newer_file.rs`); until then it mitres the corners,
//! builds at an angle of 0 where there is a direction, and refuses several chains, as it always
//! did. An angle given there is saved beside the direction it kept: it stands, and the direction
//! is not used. An extension changed there to another mode is saved with the keys it kept, and with
//! a `face` (#35407) it kept: `Document::from_json` drops all three from a mode other than Angle.
