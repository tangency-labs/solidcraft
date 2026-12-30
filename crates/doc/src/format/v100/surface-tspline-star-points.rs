//! A `SurfaceTspline` definition may save `charts` (further rectangles of grid lines, each
//! `{s, t, runs}` as the definition's own, a knot value being `null` where it is carried from a
//! lower chart through a join) and `joins` (`{"a": [chart, side], "b": [chart, side]}`, chart 0
//! being the definition's own grid) gluing whole sides, so the cage may have star points where 3 or
//! 5 and more charts meet, and rings round holes. `points` and `weights` then list every cage point
//! once, in the order the points first appear: chart 0's in its vertex order, then each further
//! chart's. An attachment may save `chart` (default 0): its side is that chart's, and it ties the
//! whole side of the sheet that chart side lies on (the run of chart sides between two corners of
//! the sheet, through the points where two charts meet on it), saved named by the run's lowest
//! chart (its lowest side on a tie), so each side of the sheet has one name. Written only when a
//! cage has more than one chart or an attachment is not on chart 0, so a design without star
//! points saves exactly as before, and older designs are not rewritten. Releases 0.69.0 to 0.69.2
//! (format 97, `v97/surface-tspline.rs`) know T-spline Surface but read no definition with a key they
//! don't know, so they can't read one with `charts`: they warn about the newer format number, name
//! the feature, keep its place on the timeline with an error in place of its sheet, and keep it as it
//! was when saving.
