//! A drawing's dimension may save its own `"text_gap_mm"` (#32090): the gap on paper between its
//! text and its dimension line or leader, 0.1 to 10 mm. `drawing.dimension.edit` sets it, and
//! `null` takes it off. An ordinate set has none. A dimension without the key keeps the 1 mm gap
//! every dimension kept before, and its extension lines keep their own gap either way, so older
//! drawings have no key and nothing in them is rewritten. The last release does not know the key:
//! it opens a drawing that has it with a warning about the newer format, sets each dimension that
//! uses it aside (not drawn, not editable) with anything attached to it, keeps them through a save,
//! and opens the rest.
