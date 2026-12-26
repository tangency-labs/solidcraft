//! A design saves `certify_geometry: true` when its "Certify geometry" setting is on: its blends,
//! corner patches and offset sheets are built with their bounds proved, as every design was built
//! before the setting. Off (the default, not written) they are built by sampling their exact
//! definitions, several times faster, and the faces so built are kept as unchecked with the
//! saved model (`unchecked_faces`, beside each body's record; the records are as before); whatever
//! asks for the proof (an export, a check of the bodies, a later feature that fails and is run
//! again certified) proves them, and nothing refuses them. A design saved before the setting
//! has no field and reads as off; no migration.
//! The last release warns that a design from this format comes from a newer one and asks for an
//! update. It does not know the setting and builds every design with the proofs; the models it
//! finds saved with a design built with the setting off are kept apart by their cache keys, so it
//! builds such a design again rather than read them.
