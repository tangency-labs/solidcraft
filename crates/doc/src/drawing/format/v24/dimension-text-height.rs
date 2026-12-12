//! A drawing saves `"text_height"` (the millimetre height its dimension texts are set at, 1 to 50,
//! the drawing's default 3.5): `drawing.create` and `drawing.set` set it, `drawing.dimension.add`
//! and `drawing.dimension.edit` may set a dimension's own `"text_height"` (an older drawing's
//! dimension has no key and keeps the drawing's height). Older drawings have no `"text_height"` key
//! and keep setting their texts at 3.5, so nothing in them is rewritten. The last release does not
//! know the keys: it opens a drawing that has them with a warning about the newer format, and keeps
//! each drawing as saved, through a save, without drawing its dimension texts at the set height.