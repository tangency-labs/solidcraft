//! A Surface Sweep along a body's edges (`path_body`) saves `edge_path_stays: true` (#36288): it
//! follows its `stays_surface`, so a result whose shells close is a closed surface body, as along
//! a sketch's curves. Sweeps saved before it say `"stays_surface": true` there but made a solid of
//! a closed result all the same. They have no `edge_path_stays` and still make that solid, so the
//! joins, cuts and measurements after them keep their result and nothing in them is rewritten. The
//! same holds for a sweep the last release adds to a design this build saved. The last release
//! opens a design that has the field with a warning about the newer format number, keeps the field
//! it can't read, and makes those closed results solids.
