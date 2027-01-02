//! A sketch may save `point_names`, the user's names of its points by point id, whose coordinates
//! expressions read as `name.x`, `name.y` and `name.z`; a design link may save `points`, the named
//! points of the design it links with their coordinates, read as `component::name.x`. Older designs
//! have neither and read as before. The last release warns about the newer format, opens the design
//! without the names and keeps both fields when saving.
