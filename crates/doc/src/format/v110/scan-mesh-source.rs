//! A mesh made from a scan keeps the cloud identity, revision, placement, sample
//! numbers and projection settings on its feature. Older meshes have no scan source.
//! The last release warns about the newer format, opens the embedded mesh and
//! preserves the extra information it cannot read.
