//! A Loft or Surface Loft made since #38055 measures how fast an end above g0 leaves a circle
//! between points on the circles, so between two circles about one axis it is round, and is saved
//! with `measured_ends`. A loft without the field, so every one the last release saved, keeps the
//! speeds it was made with (the distances between the control points of the circles' arcs), which
//! crease it by some degrees at each quarter of the circle: a design saved before keeps its shape,
//! and its edits still reach it. Every edit keeps those speeds, of its sections and ends too; a
//! loft made again has the field. Older designs need no step: the field missing says it. The last
//! release opens a design with this change with a warning about the newer format, keeps the field
//! it cannot read when saving, and builds such a loft with the old speeds.
