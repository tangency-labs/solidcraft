//! Save the welds turned off (#24180 W36): `suppressed_welds`, a design-level list of weld ids
//! beside the weld records, written only when not empty. The records themselves are unchanged.
//! Older designs have no list, and nothing changes for them. The last release reads a design with
//! the list as a newer file: it leaves out only the list it does not know and reads every weld,
//! so a weld that was off is built there.
