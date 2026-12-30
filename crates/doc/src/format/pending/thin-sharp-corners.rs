//! A thin extrude's wall can save `sharp_corners`: its outer sides run on to a point where the curves
//! meet at less than about 29°. An older design has no such field: its walls are cut off flat there,
//! as they were, so no design needs a rewrite. The last release warns about the newer format number,
//! opens such a design, builds the wall with those corners cut off and keeps the field when it saves.
