//! A Form can carry `frozen`: the sorted IDs of its frozen points, which edits leave where they
//! are (#32506). With symmetry on, each frozen point's mirror partner is frozen too. It is saved
//! only when a point is frozen; an older design has none, and its Forms have no frozen points.
//! The last release opens a design with frozen points with a warning that a newer SolidCraft
//! saved it: its Form reader refuses the unknown key, so that Form feature keeps its place on the
//! timeline as a placeholder that reports an error when evaluated, and saving writes it back
//! unchanged.
