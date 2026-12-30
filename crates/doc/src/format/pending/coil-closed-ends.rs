//! A coil may save closed end turns: `"closed_start"` and `"closed_end"`, how many of its
//! revolutions at each end climb hardly more than the wire is high, and `"ground_ends": true`,
//! those ends cut flat across the axis (#24873).
//! Without them (every older design) the coil keeps one pitch from end to end, so nothing is
//! rewritten. The last release warns about the newer format number, builds such a coil at its one
//! pitch and keeps the fields it does not know when saving.
