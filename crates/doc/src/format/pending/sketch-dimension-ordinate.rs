//! A sketch dimension can save `"ordinate"` (#42945), the style that shows its value at the end of
//! one line from the measured point: `{}` for a value in its automatic place, and `"text"` (with
//! `"from_first"` when it is from the first of the two measured points) for one put somewhere by
//! hand. An older design has none and needs no step: its dimensions keep the normal style and save
//! the same bytes. The last release opens a design with one with the newer-file warning and shows
//! the dimension in the normal style, because its typed reading leaves the field out; the value and
//! the geometry are the same. Saving there puts the field back by the constraint's place in the
//! sketch's list, so only while the sketch has as many constraints as it had: after one was added
//! or removed the style is lost and the dimension is a normal one. Only the look is lost, and a
//! style put back on a constraint that can't be ordinate shows nothing.
