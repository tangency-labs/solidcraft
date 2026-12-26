//! `FeatureKind::EditFace` (Edit Face) can save `driven`: control points moved by a displacement
//! given as expressions. Each entry has `by` (three length expressions, along X, Y and Z of the
//! body's frame) and `points` (`at`, a point's u and v index in the field's net, and `weight`, how
//! much of the displacement it takes, left out when it is 1). Every evaluation works the
//! expressions out and adds these moves to `field`, which keeps the moves given as numbers.
//!
//! An older design has none, and its Edit Face builds exactly as before. The last release opens a
//! design that has them with its notice that a newer SolidCraft saved it, and builds the edit
//! without these moves.
