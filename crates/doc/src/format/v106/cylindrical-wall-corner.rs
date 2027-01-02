//! Tight corner records can now carry one planar and one cylindrical wall. Their existing
//! support fields define a smooth rational fan rebuilt from the real wall offsets. Older
//! designs with two planar walls retain their original construction. The last release opens
//! a newer design with a warning and preserves data it cannot rebuild. No migration is needed.
