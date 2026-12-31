//! A Midsurface feature may save a `tolerance` (#24360): how far the sheet of a freeform wall (two
//! faces that are not two planes or two coaxial cylinders, one the other's offset) may lie from the
//! wall's true mid-surface. Older designs need no transformation: they have no `tolerance`, which
//! means each wall's default, and the flat and round walls they hold build exactly as before. The
//! last release warns about the newer format number; it can't read the `tolerance`, so it keeps
//! what it can't read, and a stored pair of freeform faces is not one it pairs: the feature fails
//! there instead of building.
