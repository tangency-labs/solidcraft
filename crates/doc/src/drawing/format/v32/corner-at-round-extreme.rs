//! A dimension's point can be the outermost point of a circle or an arc, along the direction the
//! dimension measures (#28247): one named edge with `extreme: "low"` (least far along that
//! direction) or `"high"` (farthest). Written only on a linear, chain, baseline or ordinate
//! dimension measured horizontally, vertically or along a direction, when a point picked where no
//! corner is lies there. An older drawing has none, and its points read as they did. The last
//! release can't read the field, so it warns about the newer format number, sets the record that
//! uses it aside and keeps it through a save, and opens the rest.
