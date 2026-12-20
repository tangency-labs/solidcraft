//! A sheet may save `"scale"` (paper : model, `"1:2"`): set by `drawing.sheet.set`, and `null` takes
//! it off. A base or flat pattern view on it may then save no scale of its own: it draws at the
//! sheet's. Written only on a sheet given a scale. Older drawings have no key and each of their base
//! views keeps the scale it has, so nothing in them is rewritten. The last release can't read the
//! key, so it warns about the newer format number, sets the sheet that uses it aside with
//! everything on it, keeps them through a save, and opens the rest.
