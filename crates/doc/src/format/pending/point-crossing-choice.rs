//! A construction point through two edges, or at an edge and a plane, saves the crossing chosen among
//! several as `crossing` (#36620): where it was (`at`), the directions of the two there (`along`,
//! `across`), the sides the two lie to (`facing`: the normals of their planes, zero where there is
//! none), its place among the `of` crossings that go the same way (`place`), and how far along the
//! first curve and the second it was (`own`, each from 0 to 1). A design saved without `own` reads,
//! and where closed curves cross the same way more than once it takes the crossing nearest `at`, as
//! before. The plane of a
//! point at an edge and a plane can now be a curved face. An older design has no `crossing` and
//! builds the same points. The last release opens a design that has one with a newer-format warning
//! and reads the picks without the choice: it does not build a point on a curved face or where two
//! curves cross, and puts one with a crossing chosen on straight picks where their lines meet. Where
//! a round edge or another curve crosses a flat plane twice it goes by Other side (`other_side`), not
//! by the crossing chosen, or takes the point where a round edge's axis meets the plane; where a curve
//! crosses it more often it builds no point.
