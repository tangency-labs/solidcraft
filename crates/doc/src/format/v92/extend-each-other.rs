//! Surface Extend can extend two faces at each other (#31078): a `SurfaceExtend` feature's
//! `up_to` may be the word `"each_other"`, its two `edges` the end edges of two faces at a corner
//! they share, each face continued until it reaches the other's surface and both cut and sewn
//! where they meet. Older designs need no transformation: none of them says `"each_other"`, and
//! every `up_to` they hold means what it did. The last release warns about the newer format
//! number; it can't read the new `up_to`, so it keeps what it can't read and the feature fails
//! there instead of extending.
