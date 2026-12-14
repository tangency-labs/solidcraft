//! A Box feature can carry `turn`: a rotation (a 4 x 4 matrix with no translation) the box is
//! turned by about its stored corner (its centre when centred). It is saved only when set, by a box
//! moved or pasted into a component placed turned, so the box keeps its place in the world.
//! An older design has no `turn` and its boxes stay square to their component, as they were built.
//! The last release opens a design that has it with a warning and keeps the field, which it
//! can't read, when it saves.
