//! An attached side of a `SurfaceTspline` (T-spline Surface) may save `curves`
//! (`[{"sketch": id, "curve": id}, ...]`) in place of `body`, `edges`, `edge_names` and `pins`: the
//! side runs along that chain of sketch curves (planar or 3D) at `order` `g0`, found on every
//! rebuild by sketch and curve id, so it follows edits of the sketch; a curve that is gone fails the
//! feature, asking for the side's curves to be picked again. Written only for such a side; other
//! designs, attachments to edges included, save exactly as before, and older designs, which have
//! none, are not rewritten. Releases 0.69.0 to 0.69.2 do not know attached sides: they build the last
//! fit as a plain sheet and keep the side when saving, as `surface-tspline-attach.rs` says.
