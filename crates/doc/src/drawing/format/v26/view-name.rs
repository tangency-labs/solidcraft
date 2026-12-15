//! A view may save `"name"` (what the person named it, one line of at most 256 bytes): set by
//! `drawing.view.edit`, and `""` takes it off (#24734). Written only on a named view. Older
//! drawings have no key, and their views keep the names the app gives them, so nothing in them is
//! rewritten. The last release can't read the key, so it warns about the newer format number, sets
//! the view that uses it aside and keeps it through a save, and opens the rest.
