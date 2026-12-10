//! A Pattern on Path can save `straight_spacing: true`: its spacing is then the straight distance
//! from each copy's start to the next one's, both on the path, instead of the distance along the
//! path, as a chain's links sit on their pins; copies that turn with the path also lie along that
//! line. An older design has no such pattern, and leaving the field out keeps the spacing measured
//! along the path. The last release opens a design that has it with its notice that a newer
//! SolidCraft saved it, ignores the field, and spaces those copies along the path, so on a bend
//! each copy's end misses the next one's start by the difference between the arc and its chord.
