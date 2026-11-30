//! A two-distance or distance-and-angle chamfer may save `"first_face"`, a point that picks the
//! face each edge's first distance runs along (#15067). Without it (every older design) each
//! edge's first face is the one facing up most, as before, so nothing is rewritten. The last
//! release warns about the newer format number, opens what it can read and keeps the rest
//! (`crates/doc/src/newer_file.rs`): it builds such a chamfer with the face facing up most, and
//! saves the field back as it came.
