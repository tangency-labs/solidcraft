//! A Rib or Web feature (`FeatureKind::Rib`) can carry `thickness_side`: `"side1"` or `"side2"`
//! (omitted when `"center"`, the default) to place the whole thickness on one side of the sketch
//! curve (`direction: normal`) or sketch plane (`direction: in_plane`) (#31936). Older designs have
//! no such key and stay centred as before. The last release opens a design that has it with a
//! warning about the newer format and keeps the key, which it doesn't read, when it saves.
