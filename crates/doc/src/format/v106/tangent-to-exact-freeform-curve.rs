//! A line, circle or arc tangent to a spline, conic or ellipse touches the exact curve, where it was
//! held to an estimate from samples of it and a small circle could end up inside it (#39671). Nothing
//! new is saved, and no design is rewritten. An older design with such a tangent shows its saved model
//! first and solves that sketch once more beside it. The open names each sketch that moved, which is
//! shown as rebuilt; a body made from it is kept as saved, and Undo shows the rebuilt one. The last
//! release warns about the newer format number and solves the sketch with the estimate.
