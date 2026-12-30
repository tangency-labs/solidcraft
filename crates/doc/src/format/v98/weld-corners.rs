//! Save how a weld's bead turns its path's corners: `corners` (mitred, rounded or wrapped), one
//! field that edge welds and fillets share. A weld that never chose saves none, and older designs
//! have none: an edge weld reads `wrap_corners` as before (wrapped, else following the material to
//! a mitre). The last release warns about the newer format and preserves the weld data it cannot
//! read when saving.
