//! A line, circle or arc tangent to an open spline or conic runs along it where they touch at its end,
//! where passing through the end at any angle was enough (#39670). Nothing new is saved, and no design
//! is rewritten. An older design with such a tangent shows its saved model first and solves that sketch
//! once more beside it; the open names each sketch that moved, as for `tangent-to-exact-freeform-curve`.
//! The last release warns about the newer format number and solves the sketch as it did.
