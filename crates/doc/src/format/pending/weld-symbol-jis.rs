//! Save a weld's symbol in JIS Z 3021:2016: `symbol_standard` `jis_z_3021_2016`. Older designs have none and
//! nothing about them changes. The last release does not know the name: it warns about the newer format
//! number and, as one weld it cannot read is enough for that, leaves out the list of welds whole. It puts the
//! list back as it was when saving, but only while no weld was added in that version: the added ones then take
//! its place. It never draws the weld in another standard.
