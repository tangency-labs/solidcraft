//! A `cell_grid` feature can carry a grade: `grade_from` (`{"point": id}` or `{"curve": id}`, a
//! point, line or arc of the grid's own sketch), `grade_range`, `size_far`, `web_far`,
//! `depth_far` and `size_min` (length expressions) and `grade_curve` (`"linear"` or `"smooth"`),
//! each absent when not set. Each cell's size, web or depth then blends with its centre's distance
//! from the origin, from the feature's own value to the far one at the range; a graded grid's
//! `clip` is `"whole"` or `"free"`. Older designs have none of these fields, so nothing in them is
//! rewritten. The last release warns that the design has a newer format, opens it and keeps the
//! fields on save, but builds the grid without the grade: every cell at the feature's own size,
//! web and depth.
