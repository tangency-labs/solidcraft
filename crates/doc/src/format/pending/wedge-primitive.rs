//! A design can hold wedges (#23228): a `wedge` feature with the lowest corner of its box
//! (`corner`), the box's `length`, `width` and `height` along x, y and z, the x and z spans of its
//! face at y = `width` (`top_x_min`, `top_x_max`, `top_z_min`, `top_z_max`, measured from the
//! corner), and its `operation` (new body, join, cut or intersect) like the other primitives.
//! Older designs need no transformation: they have no such feature. The last release asks for an
//! update instead of meeting it (the newer format number).
