//! A Chamfer saves `overflow`: what a chamfer bigger than a face beside its edge does at that
//! face's far edge (#36390). `keep_edges` ends it on that edge; `roll_past`, the default, cuts on
//! past it, as every chamfer was built before the option. Only `keep_edges` is written: an older
//! design has no `overflow`, and its chamfers read as `roll_past` and rebuild as they were. The
//! last release warns about the newer format number, opens what it can read and keeps the rest: it
//! ignores `overflow` and cuts every chamfer past the edge.
