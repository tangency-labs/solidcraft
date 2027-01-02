//! A solid loft's end above `g0` takes an angle (#46177): a `loft` feature's `leave` can hold an
//! `angle` other than 0 for an end whose `continuity` is `g1`, `g2` or `g3`. Both fields are
//! older; only the two together at one end are new. The angle turns the direction the loft leaves
//! in from square to the section, or from the drafted walls beside it. Older designs need no
//! transformation: no loft that builds has the two together, as every release before refused them,
//! so their result is unchanged. The last release warns about the newer format and keeps both
//! fields when saving; it refuses such a loft when it makes it again, until the angle is 0 or both
//! ends are `g0`.
