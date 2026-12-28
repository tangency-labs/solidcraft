//! Surface Extend can extend up to a curve of a sketch: a `SurfaceExtend` feature's `up_to` may be
//! `{"curves": {"sketch": 1, "curves": ["l1"]}}` (the curves of that sketch by their ids, planar or in
//! space, joined end to end; `curves` is left out for all of the sketch's, and is
//! empty where the ones named have been trimmed away, which fails). The extension stops on the
//! curve swept square to it. Older designs need no transformation: none of them holds this form, and
//! every `up_to` they hold means what it did. The last release warns about the newer format number; it
//! can't read the new `up_to`, so it keeps what it can't read and the feature fails there instead of
//! extending.
