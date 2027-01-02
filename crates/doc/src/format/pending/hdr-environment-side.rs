//! Which way round a saved HDR environment is read (#46404): `mirrored: false` in the `hdr` of a
//! CPU raytrace or GPU path job says its columns go clockwise seen from above, from +X, as for
//! someone standing inside the picture. A setup without the field, which is every one an older
//! design has, keeps the reading it was saved with, columns towards +Y (left for right), so it
//! renders as before; no step rewrites it. The built-in maps are authored for that reading and
//! are saved without the field. The last release warns about the newer format number and keeps
//! what it can't read.
