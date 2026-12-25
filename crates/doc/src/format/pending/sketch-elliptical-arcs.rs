//! Sketch curves can now store an associative `elliptical_arc`: centre and major-axis point
//! indices, minor radius, and two endpoint indices held on the support ellipse by the solver.
//! Older designs load unchanged; previously trimmed ellipses stored as splines stay splines.
//! The last release opens these designs with a newer-format warning and preserves fields it
//! cannot read when saving them again.
