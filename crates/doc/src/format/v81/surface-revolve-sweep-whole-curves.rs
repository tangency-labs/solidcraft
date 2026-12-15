//! A Surface Revolve and a Surface Sweep can turn or sweep each run of spans of one spline or
//! ellipse as one wall, as Surface Extrude's `whole_curves` does: a `surface_revolve` or
//! `surface_sweep` feature's `whole_curves`, saved only when true, which new features are (a fit
//! spline through five points made four faces, each joint between two spans an edge; it now makes
//! one). Older designs need no transformation: without the field a wall is made per span, as
//! before, so their faces and the names features after them stored are unchanged. The last
//! release warns about the newer format, opens what it can read, makes a wall per span, and keeps
//! the field it cannot read when saving.
