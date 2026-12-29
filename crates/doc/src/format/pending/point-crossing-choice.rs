//! A construction point through two edges, or at an edge and a plane, saves the crossing chosen among
//! several as `crossing` (#36620): where it was (`at`), the directions of the two there (`along`,
//! `across`), and its place among the `of` crossings that go the same way (`place`). The plane of a
//! point at an edge and a plane can now be a curved face. An older design has no `crossing` and
//! builds the same points. The last release opens a design that has one with a newer-format warning:
//! it does not build a point on a curved face or where two curves cross, and puts one with a crossing
//! chosen on straight picks where their lines meet.
