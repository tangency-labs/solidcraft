//! A sketch curve may carry `cut_span`, two numbers, beside `cut_from` (#40069): a piece trimmed or
//! broken from a projected spline, ellipse or conic, and between which shares of its length it runs.
//! Such a piece is saved as an open control spline with its own knots, its inner points fixed and
//! each end held on the hidden source by a Point On Curve. Older designs have none and load
//! unchanged. The last release warns of the newer format and shows the piece in its shape as a spline
//! with fixed inner points; it doesn't compute it again when the source or an end moves, which this
//! build does as it opens the design. That release keeps `cut_span` in a sketch it doesn't edit and
//! drops it from one it does; this build then finds the shares from the shape. Break Link there drops
//! `cut_from` too, and leaves the piece an ordinary spline whose inner points stay fixed.
