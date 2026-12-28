//! A drawing's dimension may save its own `"length_format"` (#27833): `"decimal"`, written with the
//! dimension's own `decimals`, or `{"fractional_inch": {"denominator": N}}`, N one of 2, 4, 8, 16,
//! 32 or 64, as the drawing's own `length_format` is written. `drawing.dimension.add` and
//! `drawing.dimension.edit` set it. A dimension without the key writes its length as the drawing
//! does, so older drawings have no key and nothing in them is rewritten. The last release does not
//! know the key: it opens a drawing that has it with a warning about the newer format, and keeps
//! each drawing as saved, through a save, writing those dimensions in the drawing's format.
