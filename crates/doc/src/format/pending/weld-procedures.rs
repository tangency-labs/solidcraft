//! Save the design's own copies of the welding procedures its welds name (#24180 W38):
//! `weld_procedures`, each with its `number` (a weld's `wps`), what it covers, its filler, runs and
//! texts, and in `taken_out` what earlier forms of it gave welds that still have it. It is left out
//! when empty, and older designs have none: nothing changes for them. A procedure that cannot be read
//! is an error, as a weld's record is; in a newer build's file the whole list is then left out, named
//! and kept on saving. The last release warns about the newer format, draws every weld as before and
//! keeps the list it cannot read when saving.
