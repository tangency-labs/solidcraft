//! A note may save `"line_breaks": "by_script"` (#27221): its lines then also break inside Japanese and
//! Chinese text, which has no spaces between words. `drawing.note.add` and `drawing.note.edit` write it, only
//! on a note that wraps and says such text or reads a field. Older drawings have no key: their notes break at
//! spaces only, as they did, and print the same until their text, height or width is edited, so nothing in
//! them is rewritten. The last release can't read the key, so it warns about the newer format number, sets the
//! note that uses it aside and keeps it through a save, and opens the rest.
