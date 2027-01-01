//! Sheet and view sketches may hold a curvature-continuous fillet: a control point spline of degree
//! 6, one more than any spline of a sheet sketch had, with a radius constraint on it. No older
//! drawing has one, so nothing is rewritten. The last release warns about the newer drawing and
//! preserves sketches it cannot read on save.
