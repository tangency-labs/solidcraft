//! A Reduce Mesh feature saves `keep_original`. When it is false the reduced mesh takes the source
//! body's place, so the source body is left in the timeline only. Older designs have no field and
//! keep the source body beside the reduced copy, as they did. The last release warns about the
//! newer format, opens what it can read and keeps the unknown field on save.
