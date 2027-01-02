//! A `surface_midsurface` feature saves `straight_on`, only when true, which new ones are: at a
//! seam more than two sheets end on, the two that run straightest on into each other are joined,
//! whatever order the part was built in (#43010). Older designs need no transformation: without the
//! field their sheets are joined as they were, so an edge or face a later feature picked on them is
//! still there. The last release warns about the newer format, joins the sheets its own way and
//! keeps the field it cannot read when saving.
