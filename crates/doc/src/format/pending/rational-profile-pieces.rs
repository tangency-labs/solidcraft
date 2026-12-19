//! A profile region a design saves (a sheet recess's or pocket's region, a converted sheet's
//! boundary) may hold a weighted spline's span as a rational piece (`"type": "rational"`, its
//! degree, control points and weights, #34064) where it held the span's 24 chords. An older
//! design has none, and reads as before. The last release warns about the newer format number,
//! opens what it can read and keeps the rest.
