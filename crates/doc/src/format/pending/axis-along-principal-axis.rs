//! A construction axis can follow a principal axis of inertia of bodies: it saves their names
//! and the axis' number (`{"type": "principal", "bodies": [...], "number": 1}`), not where it
//! was. Older designs have no such axis and open unchanged. The last release warns that the
//! design is newer, and keeps the axis as it was saved without placing it.
