//! Save a feature control frame that controls the axis of a whole round hole or boss, picked by a
//! rim or its wall (#35507): its `controls` is `{"axis": {"edge": …}}` or `{"axis": {"face": …}}`,
//! holding the edge or outline it was picked by as `edge` and `face` controls hold them. Older
//! drawings have no such frame, so their frames keep their meaning, and nothing is rewritten. The
//! last release can't read the key, so it warns about the newer format number, sets aside only the
//! frames that control an axis, keeps them through a save, and opens the rest.
