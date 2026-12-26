//! A sketch link may carry `source_runs` (#40082), which way the spline that it projects from another
//! sketch runs, where that may not be the way the stored copy does: `other_way` where the spline was
//! reversed while the link was frozen, `unknown` where nothing says. Reversing a spline turns the
//! copies other sketches store of it since this change. Older builds left them, so each projection of
//! a sketch spline in an older design is marked `unknown` as it opens, and until its sketch is stored
//! again the shape and the places of the ends tell, as in the last release the places did. Nothing else
//! is rewritten. The last release warns about the newer format number and opens the design; it keeps
//! `source_runs` in a sketch it doesn't edit and drops it from one it does.
