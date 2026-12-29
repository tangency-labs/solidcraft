//! A Tab saves `named_by_sketch: true`: the walls it adds to the sheet are named after the curves of
//! its sketch (`F4:side:l7`), as a cut's walls are, so a flange or another step on one stays there
//! when the tab moves (#40861) or another outline of its sketch is deleted (#43503). Before, such a
//! wall had a number (`F4:face:8`) or its place on the panel (`F3:far:...`), which another wall can
//! take. A Tab saved without the field (every older design) keeps those names, and what later steps
//! picked by them, so older designs need no step and open with the same result. The last release
//! warns about the newer format number, opens what it can read and keeps the rest
//! (`crates/doc/src/newer_file.rs`): it names the walls as before, so it finds a step picked on one by
//! its point, or says that the edge must be picked again.
