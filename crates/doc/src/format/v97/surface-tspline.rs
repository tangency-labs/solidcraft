//! A `SurfaceTspline` feature (T-spline Surface, #446): a `definition` holding the T-spline whole,
//! in its own frame: `placement` (origin and axes), `degree` (odd, along s and t), the knot values
//! of the grid's columns `s` and rows `t`, the grid edges present as `runs` along lines
//! (`{"column": [line, from, to]}` or `{"row": [line, from, to]}`), and one control point in
//! `points` and one weight in `weights` per grid vertex, row by row. It makes a sheet through the
//! T-spline, exactly. A new feature type: older designs have none, so nothing is rewritten. The
//! last release warns about the newer format number, cannot build the feature (it reports the
//! unknown feature type) and keeps it when saving.
