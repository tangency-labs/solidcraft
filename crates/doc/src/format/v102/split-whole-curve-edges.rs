//! Split Face and Surface Trim by sketch curves save `whole_curves` (in the split, and in the
//! trim's `curves`): each spline cuts flat faces as one edge where it can, not one per span
//! (#37150). An older design has no such field and cuts span by span, as it was saved, so what
//! is built on a span's edge or face still finds it. The last release warns about the newer
//! format number, opens what it can read and keeps the rest: it ignores `whole_curves` and cuts
//! span by span.
