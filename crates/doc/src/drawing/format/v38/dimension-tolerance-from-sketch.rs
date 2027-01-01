//! A dimension brought in from a sketch saves which sketch dimension's tolerance and role it shows
//! (`tolerance_from`, #39134), never the tolerance itself: that is read from the sketch each time. A
//! dimension of an older drawing has none, so it shows only a tolerance of its own and the drawing
//! looks as it did; nothing is rewritten. The last release can't read the key: it warns about the
//! newer format number, sets aside only the dimensions that have it, keeps them through a save, and
//! opens the rest.
