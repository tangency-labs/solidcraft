//! A fillet with `fit: reduce` may save `saved_radii`: the radius each of its edges was rounded with
//! (`used`) and the radius asked for then (`asked`), in mm. A design another version saved gets it
//! as its file is read, from the radii in the file's own model cache (`states[].fitted` of
//! `cache/model.json`; `crate::saved_radii`), so there is no step over `document.json` here. The
//! round is then built at those radii, whatever this version could fit, on every rebuild that asks
//! for the same radius on as many edges; where they no longer build it is reduced as a new one is.
//! An edit of the fillet that changes its edges, radius or fit drops them. An older design without
//! a model cache, or a signed one (its signature does not cover the cache), gets none: its
//! reduced rounds take the largest radius that fits now, and opening says so. The last release
//! opens a design with this change with a warning about the newer format, reduces every such round
//! as it always did, and keeps the field it cannot read when saving.
