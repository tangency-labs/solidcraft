//! A revolve's `to_ref` can name a plane that does not hold its axis, which was refused before, or
//! a planar face of a body: a `{type: plane}` reference whose plane is a face plane, captured from
//! `{face: [x, y, z]}` and found again on the face as the model changes. The solid then ends in
//! that plane: each point of the profile turns until it meets it. `to` holds the picked point (a
//! point on the face, or the plane's origin), so the revolve still reads as To Object. Older
//! designs need no transformation: a plane through the axis and a construction point keep their
//! meaning, and no saved design held such a plane, since it was refused. A build that knows
//! `to_ref` but not this form opens the design and keeps the reference, and refuses the revolve as
//! a plane that does not hold the axis; the last release turns to the saved point instead.
