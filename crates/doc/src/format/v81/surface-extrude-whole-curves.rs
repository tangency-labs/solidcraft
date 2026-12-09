//! A Surface Extrude can sweep each run of spans of one spline or ellipse as one wall, as
//! Extrude's solid walls are: a `surface_extrude` feature's `whole_curves`, saved only when true,
//! which new features are (a fit spline through five points made four faces, each joint between
//! two spans an edge; it now makes one). Older designs need no transformation: without the field
//! a wall is swept per span, as before, so their faces and the names features after them stored
//! are unchanged. The last release warns about the newer format, opens what it can read, sweeps
//! a wall per span, and keeps the field it cannot read when saving.
