//! A section of a surface loft (`SurfaceLoft`) takes `point` (#26416): a point of its sketch the
//! walls close at, instead of a chain, and `tip`, how they close there (left out when pointed).
//! Both default to none and are left out then, so older designs read unchanged. The last release
//! opens a design that has one with a warning about the newer format. It reads such a section as
//! its whole sketch, so the loft fails there with a message, and it keeps the fields it cannot
//! read, writing them back when the design is saved. No rewrite step.
