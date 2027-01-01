//! Saved finish variants hold sparse occurrence overrides and shot names. Render
//! requests can also carry a snapshot of the overrides. Absent fields are empty.
//! The last release warns about the newer format and keeps fields it cannot
//! read. It cannot apply these choices. No migration is needed.
