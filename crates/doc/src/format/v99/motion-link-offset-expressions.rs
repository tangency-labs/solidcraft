//! A plain motion link can save `offset_expr`: the expression its offset was typed as, over the
//! design's parameters, so the offset follows when a parameter changes (#34095). An older design
//! has none, and every link keeps the number it saved, as before. The last release opens a design
//! that has one with its notice that a newer SolidCraft saved it, uses the saved offset number,
//! and keeps it fixed when a parameter changes.
