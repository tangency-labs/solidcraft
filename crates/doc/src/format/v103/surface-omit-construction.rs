//! A surface built from sketch curves (Surface Extrude, Surface Revolve, Surface Sweep, Surface
//! Loft, a boundary through a loop of curves, or a boundary through a network of curves) can leave
//! construction curves out: the feature's `omit_construction`, saved only when true, which new
//! features are. A construction curve does not become a wall or a side of the patch, on its own or
//! picked together with ordinary curves. A boundary that mixes them is refused, because dropping
//! one side would build a different patch. Older designs need no transformation: without the field
//! those curves are still built into the surface, as they were, so their faces and the names
//! features after them stored are unchanged.
//! The last release warns about the newer format, opens what it can read, still builds the
//! construction curves into the surface, and keeps the field it cannot read when saving.
