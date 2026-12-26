//! A surface loft (`SurfaceLoft`) takes `keep_between` (#36116): the indices, counted from 0, of
//! the two sections it keeps the part between. All its sections still shape it. It defaults to
//! none, the whole loft, and is left out then, so older designs read unchanged. The last release
//! opens a design that has one as the whole loft, with a warning about the newer format, and keeps
//! the field it cannot read, writing it back when the design is saved. No rewrite step.
