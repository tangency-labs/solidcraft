//! Split Body by sketch curves can cut with each run of spans of one spline or ellipse as one
//! face: a `split` feature's `whole_curves`, saved only when true, which new splits by sketch
//! curves are (a fit spline through five points cut each side with four faces, an edge at every
//! joint between two spans; it now cuts one). Older designs need no transformation: without the
//! field a split cuts with a face per span, as before, so their faces and the names features after
//! them stored are unchanged. The last release warns about the newer format, opens what it can
//! read, cuts with a face per span, and keeps the field it cannot read when saving.
