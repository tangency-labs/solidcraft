//! A note may save `"rotation"` (degrees its text is turned anticlockwise about its place, 0 up to
//! 360, kept to 0.01): `drawing.note.add` and `drawing.note.edit` set it (#34834). Written only on a
//! note that is turned. Older drawings have no key, and their notes stay level, so nothing in them is
//! rewritten. The last release can't read the key, so it warns about the newer format number, sets
//! the note that uses it aside and keeps it through a save, and opens the rest.
