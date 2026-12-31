//! A Delete Face can take every round of a body up to a radius (`rounds_up_to`) instead of the
//! faces it lists: the radius is saved, and the rounds are found again each time the design
//! updates. A Delete Face without the field, so every one the last release saved, deletes the
//! faces it lists, as before, and is saved as before. Older designs need no step. The last release
//! opens a design with this change with a warning about the newer format; it cannot read the
//! radius, so it finds no faces in that Delete Face and shows it as failed. Saved there untouched,
//! the radius is kept; if faces are picked for it there, those are what it deletes from then on.
