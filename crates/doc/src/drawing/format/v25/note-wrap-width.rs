//! A note may save `"wrap_mm"` (the millimetre width its lines wrap to on paper, 1 to 5000):
//! `drawing.note.add` and `drawing.note.edit` set it, and `null` takes it off (#25829). Written only
//! on a note that wraps. Older drawings have no key, and their notes keep each line as long as its
//! text, so nothing in them is rewritten. The last release can't read the key, so it warns about the
//! newer format number, sets the note that uses it aside and keeps it through a save, and opens the
//! rest.
