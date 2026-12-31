//! A dimension on a flat pattern view can measure its sheet metal body's flat (#19754):
//! `flat_distance` (`body`, `a`, `b`, `direction`), `flat_length` (`body`, `line`, `direction`) and
//! `flat_radial` (`body`, `hole`, `diameter`). Each names places of the flat by where they lie on it
//! and which way they face, in the flat's own millimetres: `{"edge": {"at", "away"}}`,
//! `{"bend": {"at", "along", "apart"?, "made"?}}`, `{"corner": {"at", "away"}}` and
//! `{"hole": {"at", "apart"?, "made"?}}` (`drawing::flat_ref`). `made` names what made a bend line
//! (the key of the panel its bend makes) or a cut-out (the cut and its sketch curve, or the hole
//! tool and its point), the names of the folded body's faces: the place is found by it. Without it,
//! a place is the nearest of its kind facing that way, and `apart`, how far its nearest neighbour
//! was when it was saved, keeps it to less than half that far. An older
//! drawing has none and reads as it did. The last release can't read them, so it warns about the
//! newer format number, sets each such dimension aside and keeps it through a save, and opens the
//! rest.
