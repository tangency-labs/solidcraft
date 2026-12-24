//! An attached side of a `SurfaceTspline` (T-spline Surface) tied to a body's edges may save
//! `band`, after its `order`: a number, a thin continuity band's fraction of the first cell (0.1 to
//! 0.5), or `"spread"`, the cage's own reach. Left out, the side is Spread, at every order. A thin
//! band's lines are derived on every rebuild and never saved in the cage: the change of tangent (and
//! curvature) stays within the band, and outside it the sheet keeps the saved cage's shape. Where the
//! grid has no room for it beside a star point, the side is built Spread and keeps its `band`. Written
//! only for a side given a band, so every other design saves exactly as before. A fill or a replacement
//! saves none: its sides are Spread. Releases 0.69.0 to 0.69.2 do not know attached sides: they build
//! the last fit as a plain sheet, without the band's lines, and keep the side, `band` included, when
//! saving, as `surface-tspline-attach.rs` says.
