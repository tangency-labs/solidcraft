//! `shown_pick` on an Offset Surface, Ruled, Untrim or Patch feature says its picks are where the
//! source sheet, in another, moved component, is shown from the feature's component. Features
//! without it, as every older design's are, pick the sheet where it is modelled, and build as
//! before. The last release opens a design saved by this build with a warning about its newer
//! format number; it looks for a `shown_pick` feature's picks where the sheet is modelled.
