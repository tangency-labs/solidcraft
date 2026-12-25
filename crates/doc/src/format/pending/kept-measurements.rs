//! A design can keep measurements (`"measurements": [{"id", "name", "value", "items"}]`), added with
//! `measurement.add` (#39287). An item names a face, an edge or a body as a review markup does (the
//! body, the feature that made it, the lasting name and the point picked, in the body's own
//! coordinates) and which placement of its component. The measured number is not saved: it is
//! measured again when it is asked for. Older designs have none and are written as before. The last
//! release warns about the newer format number, opens what it can read and keeps the list when it
//! saves; it does not follow a body it renames there, so such a measurement is found by the feature
//! that made the body.
