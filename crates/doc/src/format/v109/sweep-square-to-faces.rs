//! A Sweep and a Surface Sweep can keep their profile at a fixed angle to the faces their path lies
//! on (#40204): `orientation` also holds `{"faces": {"body", "faces", "angle"}}`, a point on each
//! face in the feature's frame, named in `face_names` as other face picks are, and the angle the
//! profile is turned by at the path's start (left out: as drawn). A design saved before has none
//! of this in it and builds as it did. The last release does not know this orientation: it opens a
//! design that has one with a warning about the newer format, cannot read that sweep, and keeps it
//! as it is when saving.
