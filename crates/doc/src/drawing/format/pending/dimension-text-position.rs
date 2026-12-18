//! A drawing's dimension may save where its text sits (#27222): `"text_along"`, near or beyond
//! either end of its line or arc (`near_left`, `near_right`, `beyond_left`, `beyond_right`), a
//! linear dimension's or an angle's; and `"text_line"`, `above` its line or `in_line` in a break of
//! it, a linear dimension's. `drawing.dimension.edit` sets them, and `null` takes them off. A
//! dimension without them keeps its text in the middle, above or in its line as its drawing's
//! standard sets it, as every dimension did before, so older drawings have no keys and nothing in
//! them is rewritten. The last release does not know the keys: it opens a drawing that has them
//! with a warning about the newer format, sets each dimension that uses them aside (not drawn, not
//! editable) with anything attached to it, keeps them through a save, and opens the rest.
