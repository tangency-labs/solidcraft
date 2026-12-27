//! A sketch curve may carry `cut_span`, two numbers, beside `cut_from` (#40069): a piece trimmed or
//! broken from a projected spline, ellipse or conic, and between which shares of its length it runs.
//! Such a piece is saved as an open control spline with its own knots, its inner points fixed and
//! each end held on the hidden source by a Point On Curve. Older designs have none and load
//! unchanged. The last release warns of the newer format and shows the piece in its shape as a spline
//! with fixed inner points; it doesn't compute it again when the source or an end moves, which this
//! build does as it opens the design. That release keeps `cut_span` in a sketch it doesn't edit and
//! drops it from one it does; this build then finds the shares from the shape. Break Link there drops
//! `cut_from` too, and leaves the piece an ordinary spline whose inner points stay fixed.
//!
//! Beside it such a piece may carry `cut_order`, where its source is a curve of another sketch: the ids
//! of the points of that curve in the order it ran through them (`source.points`, with `closed`), of a
//! projection of a projection those of the curve that was drawn, and where the projection started and
//! ended then (`ends`). Read again, the ids tell whether the curve was reversed since. A sketch may
//! carry `replaced`, how many times other points were put under its ids, by Replace Sketch with
//! `keep_ids` or by Repair Link: `source.replaced` has that number of each sketch on the way, and with
//! others the ids say nothing. Without `cut_order` the shapes tell, and where they don't the piece is
//! released where it is, with a warning. The last release says that it doesn't read them and that
//! saving keeps them. Where it stored the projection again from a curve that ran the other way, the
//! ends aren't where `ends` says, and this build doesn't go by the ids. It doesn't count `replaced` on,
//! though: points that it put under the ids of others are taken for those.
