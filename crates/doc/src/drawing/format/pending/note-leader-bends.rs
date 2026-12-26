//! A note may save `"leaders"` (how its leaders run, by their numbers: 0 its anchor's, then its
//! branches'), each with up to four `"bends"` (millimetres of paper from the note's place, in order
//! from the arrow to the text) and `"shape": "curve"` for a smooth curve through the same points
//! (#37703). `drawing.note.add` and `drawing.note.edit` set them. Written only on a note with a leader
//! that bends or curves. Older drawings have no key, and their leaders stay straight, so nothing in
//! them is rewritten. The last release can't read the key, so it warns about the newer format number,
//! sets the note that uses it aside and keeps it through a save, and opens the rest.
