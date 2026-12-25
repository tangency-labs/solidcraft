//! An Endplate Connector can turn the plates of each end about the end's profile centre, in the
//! plane of the end face: `turn` on an end of a `frame_end_plate` feature, in degrees,
//! anticlockwise seen from outside the member, saved only when not 0. Older designs have none and
//! need no migration: their plates stand as before. The last release warns about the newer format
//! and keeps the rest of the design; it can't build a connector with a turned end.
