//! A Rib or Web can save `limit_bodies`, the names of the bodies the wall grows to (#36491).
//! Older designs omit the list and keep using all bodies. The last release opens a newer design
//! with a warning and preserves the list it cannot read when saving.
