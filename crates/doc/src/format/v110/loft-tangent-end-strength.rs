//! A solid loft's end above `g0` takes a strength (#33518): a `loft` feature's `leave` can hold a
//! `strength` other than 1 for an end whose `continuity` is `g1`, `g2` or `g3`. Both fields are
//! older; only the two together at one end are new. The strength scales how far the loft runs on
//! along the direction the continuity sets. Older designs need no transformation: no loft that
//! builds has the two together, as every release before refused them, so their result is
//! unchanged. The last release warns about the newer format and keeps both fields when saving; it
//! refuses such a loft when it makes it again, until the strength is 1 or both ends are `g0`.
