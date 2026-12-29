//! Project to Surface can save an axis as the direction of a sketch link (`on_surface`,
//! `profile_on_surface`, `on_plane`): `direction: "x"`, `"y"` or `"z"`, an axis of the component that
//! holds the sketch. Older designs save `"curve"` or nothing and need no change. The last release
//! warns about the newer format, opens what it can read and keeps the rest on save.
