//! A Surface Trim feature (`surface_trim`) that cuts with sketch curves can list the ids of the
//! sketch's 3D curves in `curves.curves` (`["w1", …]`), where only planar curves were (#37083),
//! and with an empty list cuts with every 3D curve of a sketch that has no planar curves. They are
//! swept along `curves.direction`, or without one along the surface's mean normal at each chain.
//! Older builds refused both, so no older design has a trim that means something else now, and
//! nothing in older designs is rewritten. The last release opens a design that has one with a
//! warning about the newer format, keeps the feature as saved and fails to rebuild it ("unknown
//! curve `w1`", or "sketch has no curves to trim with" when the list is empty).
