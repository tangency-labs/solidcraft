//! An Offset Surface, Ruled or Untrim whose source body is in another, moved component saves
//! `picks_on_bodies: true` next to `shown_pick` (#41126): its picks are kept in the source body's own
//! frame, so they stay on their faces and edges when its part moves. Designs saved before it have no
//! `picks_on_bodies`: their picks are in the frame of the feature's component and are read there as
//! before, so what they build does not change. They need no rewriting: a JSON step has no placements
//! to take the points through. Picked again, the feature saves the new field. The last release warns
//! about the newer format number, keeps the field it can't read and looks for the picks where the
//! source is shown: it can then refuse the feature, or take another face or edge.
