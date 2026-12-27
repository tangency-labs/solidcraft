//! Save floating welds (T79): a weld with no picks on parts saves `path`, the sketch's feature id
//! and its curves' ids, and may save `angle` (a fillet's between its legs, a groove's α or β, in
//! degrees), `flip_up` (the second leg or the groove below the sketch) and, on a butt weld, the
//! size `t` (the plates' thickness), `root_face` and `root_radius`. `path` may name closed contours
//! (`contours`, each by the curves of its outer loop) beside or instead of its `curves`. A groove
//! weld's symbol may save its root gap (`gap_mm`) and its included angle (`angle_deg`). Older
//! designs have none: every weld is picked on parts, as before. The last release does not know
//! them: it warns about the newer format and preserves the weld data it cannot read when saving.
