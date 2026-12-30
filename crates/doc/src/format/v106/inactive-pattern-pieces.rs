//! A suppressed joined Pattern or one past the marker saves `inactive_pattern_pieces`, the
//! copies in its pieces when it last ran. This keeps names with their copies if the inputs
//! change before it runs again (#40123). Older files have no record and start tracking on
//! the first build as before. The last release warns about the newer format, keeps the field
//! and ignores it, so edits there can still move a name to another copy.
