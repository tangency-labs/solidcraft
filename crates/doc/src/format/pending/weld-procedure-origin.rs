//! Save where a design's copy of a welding procedure came from (#24180 W38): `origin` in an entry of
//! `weld_procedures`, the random mark the procedure has in the user's own weld library, so a procedure
//! changed there later is told from another shop's of the same number. It says nothing of whose library
//! that is, and is left out of a procedure entered in the design itself. A design without it changes
//! nothing: its procedures count as its own. The last release, which reads no weld procedures, keeps it
//! with the list when saving.
