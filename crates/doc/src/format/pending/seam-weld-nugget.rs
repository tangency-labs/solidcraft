//! Save a resistance seam's nugget (T353): `spot_look` now also sets a seam weld's look (`ball`
//! the nugget alone, `marks_ball` the marks and the nugget), and `nugget_depth` is the fraction of
//! each sheet the nugget reaches into. Older designs have neither on a seam: it shows its marks,
//! as before. The last release refuses `nugget_depth` as an unknown field; it warns about the
//! newer format and keeps the weld data it cannot read when saving.
