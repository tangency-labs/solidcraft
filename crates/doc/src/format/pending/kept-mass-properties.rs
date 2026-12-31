//! A kept measurement can be a `mass`, `surface_area`, `center_of_mass`, `center_of_volume`,
//! `inertia`, `principal_moments`, `radii_of_gyration` or `second_moments_of_area` too (new words of
//! `value`), of any number of bodies or of a `component` (a new `type` of item, with its
//! `component`, `path` and `placed`, and no body). An `inertia` that is not about the centre of
//! mass saves `about`: a `type`, and with it `at`, `along`, `item` or `feature`. No number is saved.
//! An older version keeps these measurements and lists them as not measured. No step is needed.
