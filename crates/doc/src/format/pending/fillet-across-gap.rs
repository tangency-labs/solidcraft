//! A Fillet between two faces that share no edge saves style `across_gap` and two named faces,
//! one of each side, and in `near` the point near the one round it makes, if one was picked.
//! Older designs have no such fillet and keep theirs. The last release warns about the newer
//! format number, opens what it can read and keeps the rest, including the unrecognised fillet.
