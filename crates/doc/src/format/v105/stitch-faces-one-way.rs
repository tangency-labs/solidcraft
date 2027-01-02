//! A `stitch` and a `surface_midsurface` feature save `faces_one_way`, only when true, which new
//! ones are: two sheets that run on into each other across a seam a wall stands on are joined
//! there, so they face the same way whatever the order they were picked in (#38412). Older designs
//! need no transformation: without the field their sheets are sewn as they were, so an edge or face
//! a later feature picked on them is still there. The last release warns about the newer format,
//! sews the sheets its own way and keeps the field it cannot read when saving.
