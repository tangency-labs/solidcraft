//! An attached side of a `SurfaceTspline` (T-spline Surface) tied to a body's edges may save
//! `edge_orders`, after its `order`: `[{"edge": [x, y, z], "edge_name": name, "order":
//! "g0"|"g1"|"g2"}, ...]`, the edges of its chain that meet the faces beside them at their own
//! order rather than the side's (per-edge orders), the side eased from one order to the next over
//! about one cage square. Each edge is found on every rebuild by its persistent name, as the
//! chain's edges and the pins' are; the point, in the feature's frame, is where the name is looked
//! for first. Written only for a side with such an edge, so every other design saves exactly as
//! before, and older designs, which have none, are not rewritten. Releases 0.69.0 to 0.69.2 do not know
//! attached sides: they build the last fit as a plain sheet and keep the side, `edge_orders`
//! included, when saving, as `surface-tspline-attach.rs` says (`crates/doc/src/newer_file.rs`).
