//! A Sweep can sweep each run of spans of one spline or ellipse (and each run of lines in one
//! straight line) as one wall, as Extrude's walls are: a `sweep` feature's `whole_curves`, saved
//! only when true, which new features are (a profile holding a fit spline through five points made
//! four walls of it, each joint between two spans an edge; it now makes one). Older designs need
//! no transformation: without the field a wall is swept per segment, as before, so their faces and
//! the names features after them stored are unchanged. The last release warns about the newer
//! format, opens what it can read, sweeps a wall per segment, and keeps the field it cannot read
//! when saving.
