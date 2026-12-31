//! A design can keep measurements (`"measurements": [{"id", "name", "value", "items"}]`), added with
//! `measurement.add` (#39287). An item names a face, an edge or a body as a review markup does (the
//! body, the feature that made it, the lasting name and the point picked) and which placement of its
//! component. The point is kept in the body's own coordinates where that feature put the body: the
//! steps that move it later are applied when it is looked for. The measured number is not saved: it
//! is measured again when it is asked for. Older designs have none and are written as before. The
//! last release warns about the newer format number, opens what it can read and keeps the list when
//! it saves; it does not follow a body it renames there, so such a measurement is lost until it is
//! picked again.
