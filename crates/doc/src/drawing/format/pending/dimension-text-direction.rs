//! A drawing's dimension can set how its own text sits (#32740): a dimension may hold
//! `text_direction`, `aligned` (with and above its line) or `unidirectional` (horizontal), in
//! place of the way the drawing's standard sets it. Older designs need no transformation: none of
//! them has `text_direction`, and their dimensions keep following their drawing. The last release
//! warns about the newer format number; it can't read `text_direction`, so it keeps what it can't
//! read.
