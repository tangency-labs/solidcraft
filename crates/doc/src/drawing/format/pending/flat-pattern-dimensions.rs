//! A dimension on a flat pattern view can measure its sheet metal body's flat (#19754):
//! `flat_distance` (`body`, `a`, `b`, `direction`), `flat_length` (`body`, `line`, `direction`) and
//! `flat_radial` (`body`, `hole`, `diameter`). Each names places of the flat by where they lie on it
//! and which way they face, in the flat's own millimetres: `{"edge": {"at", "away"}}`,
//! `{"bend": {"at", "along"}}`, `{"corner": {"at", "away"}}` and `{"hole": {"at"}}`, each found
//! again as the nearest of its kind facing that way (`drawing::flat_ref`). An older
//! drawing has none and reads as it did. The last release can't read them, so it warns about the
//! newer format number, sets each such dimension aside and keeps it through a save, and opens the
//! rest.
