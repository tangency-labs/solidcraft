//! Save when a groove weld's backing run is welded (#24180, W51): `back_run_after` on a weld's
//! settings, true when it is laid after the groove, which its symbol shows. A run laid before the
//! groove saves none, and older designs have none: theirs is before. The last release warns about
//! the newer format number, opens what it can read and keeps the rest.
