//! A Midsurface feature may save `steps` (#32886): what its sheets do where a wall steps in
//! thickness, `one_level` (one sheet through the whole wall) or `connected` (a face between the two
//! sheets at each step), and with `one_level` a `level`, how far the sheet lies from the wall's flat
//! side. Older designs need no transformation: they have neither, which leaves each thickness a wall
//! of its own, as they were built. The last release warns about the newer format number; it can't
//! read the two, so it keeps them and builds the stored pairs as walls of their own.
