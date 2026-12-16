//! Solid extrudes save `to_next` in their extent: each part of the profile ends at the first face
//! of a body in its way. Older designs have no such field and read false, so they rebuild as
//! before. The last release warns about the newer format number, opens the design and rebuilds
//! such an extrude without the field, so as a plain distance extrude of the saved `distance`
//! (which is 0 for To Next and is then refused as zero length).
