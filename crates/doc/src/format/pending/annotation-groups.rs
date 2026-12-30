//! A model annotation can control the axis of a hole or boss (#36549, #36552): `annotations.groups`,
//! a list of `{id, component, members: [{id, faces}], size?: {plane, dimension}}`, holds the holes,
//! bosses or faces records are on, by the persistent names of their walls, and `controls` of a frame
//! or a datum feature gets the kind `group`: `{id, of: surface | axis, at}`. A frame can also hold
//! `zones` (`separate` or `combined`) and `composite_of` (the frame above it in a composite
//! tolerance): both are read and kept, and no command writes them yet, nor a group of several
//! members. Older designs need no transformation: a tolerance on one surface is still saved as
//! `face`, and without a group a design is saved as before. The last release opens a design with
//! this change with a warning about the newer format, shows none of its model annotations ("Not
//! read: section `annotations` (unknown field `groups`)"), and keeps the section it cannot read when
//! saving.
