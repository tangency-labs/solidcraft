//! A `surface_midsurface` feature's `named_by_walls`, saved only when true, which new Midsurfaces
//! are: each sheet is named after the walls it lies between (`F3:inner(F2:+x)`), where it had only
//! its number in the kernel's face order (`F3:face:1`). An edit can put the sheets in another
//! order, and a feature on one then moved to another sheet (#39456). Older designs need no
//! transformation: without the field the sheets keep their numbers, which the design's later
//! features refer to them by. The last release warns about the newer format, opens what it can
//! read and keeps the field it cannot read when saving; it numbers the sheets, so a feature on a
//! sheet named by its walls asks for its face again there when it is rebuilt.
