//! A finished Form can carry `smooth_star_points: true` in its definition (#23996): its patches are
//! fitted with one tangent plane at each smooth star point (a cage point inside the Form where
//! other than four edges meet), so the seams that end there no longer kink. Finish saves it only
//! where that fit holds. A Form saved before it has none and evaluates to the body it was saved
//! with, until it is edited and finished again: it needs no rewriting.
//!
//! It can carry `smooth_star_seams: true` as well: the patches share one tangent plane all along
//! those seams, not only at the point. One with only the first mark keeps the body it was saved
//! with. Each is saved only where the body has that fit. The last release opens a
//! design with it with a warning that a newer SolidCraft saved it: its Form reader refuses the
//! unknown key, so that Form keeps its place on the timeline as a placeholder that reports an
//! error when evaluated, and saving writes it back unchanged.
