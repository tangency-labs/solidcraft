//! A look saves `pattern` when the shaded view draws it with a procedural pattern in place of
//! its one colour: the pattern's parameters (its field, period, bends, colour stops, detail
//! layers, relief and roughness), its direction and its scale
//! (`crate::procedural_appearance::Pattern`). Older designs omit it and keep every look in its
//! plain colour, as it was drawn. The last release opens a design that has it with a warning,
//! keeps the field it cannot read, and draws the look in its colour.
