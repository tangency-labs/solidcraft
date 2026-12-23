//! A drawing can put its views' labels below them (#13044): `"label_side": "below"`, saved only
//! when it isn't the default, above, so older drawings have none and keep their labels above. A
//! view that needs no letter (a base view, or one in its projection place) can save a title: a
//! `label` whose `letter` is `""` and whose `show_letter` is false, printing the view's name and
//! its scale. A label that began as a title saves `"titled": true`: placed apart, its view takes a
//! letter, and lined up again it gives it up and is a title once more. Nothing in an older drawing
//! is rewritten. The last release (v0.69.0) doesn't know `label_side`: it warns about the newer
//! drawing format number, opens the drawing with its labels above, and keeps the field through a
//! save (`crates/doc/src/newer_file.rs`, `drawing/newer.rs`). It refuses a label with no letter, or
//! one that says `titled`, so it doesn't open a drawing with a title.
