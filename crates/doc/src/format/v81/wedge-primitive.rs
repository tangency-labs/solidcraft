//! A design can hold wedges (#23228): a `wedge` feature with the corner of its box (`corner`), the
//! box's `length`, `width` and `height` along x, y and z, the x and z spans of its face at
//! y = `width` (`top_x_min`, `top_x_max`, `top_z_min`, `top_z_max`, measured from the corner), its
//! `operation` (new body, join, cut or intersect) like the other primitives, and its `turn` where
//! a move or paste into a turned component set one, as a box's. Older designs need no
//! transformation: they have no such feature. The last release warns about the newer format,
//! opens what it can read, and keeps the wedge it cannot read when saving.
