//! A `surface_midsurface` feature saves `sheet_sides`: for each pair of `faces`, in their order, the face
//! its sheet faces, `first` or `second` (`unknown` for a pair that had no sheet). A rebuild turns the
//! sheets to it, so an offset or a thicken made from one stays on its side when the solid's faces come
//! in another order, from an edit or from another kernel (#42580). New ones save it. Older designs need no
//! transformation: without the field their sheets face as they are built, as before. The last release
//! warns about the newer format, makes the sheets face as they are built, and keeps the field it cannot
//! read when saving.
