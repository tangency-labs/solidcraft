//! Save a weld's symbol in GOST 2.312-72: `symbol_standard` `gost_2_312_72`, and the two texts it is written
//! with: `joint_standard`, the number of the standard the joint is made to, and `weld_code`, the weld's code in
//! it, each one plain line of at most 64 bytes, left out while empty. Older designs have none of the three and
//! nothing about them changes. The last release does not know them: it warns about the newer format number and,
//! as one weld it cannot read is enough for that, shows none of the design's welds. Saving there puts the list
//! back as it was, but only while no weld was added in that version: the added ones then take its place.
