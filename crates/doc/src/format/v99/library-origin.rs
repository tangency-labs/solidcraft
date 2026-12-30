//! A design material, and a look on a body, face or component, can keep a library receipt
//! (`origin: {library, entry, revision, values}`) when a command copied it from a library: the
//! library and the entry it came from, the entry's revision then, and the hash of the values
//! copied. It lets SolidCraft say whether the copy is up to date and update it from the library.
//! Older designs have no receipts and need no rewrite: their materials and looks are the design's
//! own, as before. A receipt in a shape no receipt has is not trusted: the design opens, the copy
//! is reported as having a damaged receipt, and saving leaves that receipt out. The last release
//! warns about the newer format number and opens the design with every material and look; it
//! doesn't know the receipts, so it keeps them as data it doesn't know and puts them back on save.
