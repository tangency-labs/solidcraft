//! New solid extrusions save `whole_fit_splines` in their extent. Above 2000 sketch curves,
//! one fit spline still gives one wall (#41981). Older extrusions omit it and keep a wall per
//! span there, so a saved pick such as Delete Face still removes just the span it picked.
//! The last release warns about the newer format, keeps the field it cannot read and builds
//! separate walls on large sketches, so a pick on a whole wall may no longer resolve there.
