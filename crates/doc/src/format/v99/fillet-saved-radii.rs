//! A fillet with `fit: reduce` may save `saved_radii`: a list of the rounds it was saved as, each
//! the radius asked for then (`asked`, mm) and its `edges`: the `radius` each got, the middle of
//! the edge (`at`) and its `shape` (how far its ends are, the angle between the faces beside it,
//! and, for those and every other face a round of the radius asked for could reach, its distance,
//! area, centroid and boundary). A design another version saved gets one as
//! its file is read, from the file's own model cache (`states[].fitted` and `blend_edges` of
//! `cache/model.json`, and the bodies before the fillet in `cache/bodies.bin`;
//! `crate::saved_radii`), so there is no step over `document.json` here. A rebuild that asks for
//! the same radius on edges of that same shape uses those radii, whatever this version could fit.
//! Where the shape is another, or they no longer build, the round is reduced as a new one is, and
//! the shape coming back brings them back. An edit of the fillet that changes its radius, its fit
//! or how many edges it picks drops them. An older design without a model cache, or a signed one
//! (its signature does not cover the cache), gets none: its reduced rounds take the largest
//! radius that fits now, and opening says so, as it does for one saved suppressed, which no model
//! has a size for. The last release opens a design with this change
//! with a warning about the newer format, reduces every such round as it always did, and keeps
//! the field it cannot read when saving.
