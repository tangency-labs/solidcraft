//! A Rib or Web feature (`FeatureKind::Rib`) can carry `symmetric: true`: the wall grows to both
//! sides of its curves (with `direction: normal`, to both sides of the sketch plane), each side to
//! the next face or the depth (#22902). It is saved only when set. An older design has none and
//! its ribs and webs grow to one side as before. The last release opens a design that has it with
//! a warning about the newer format and keeps the key, which it doesn't read, when it saves.
