//! Nothing new is saved for holes, but a hole whose depth ends where its axis meets a slanted or
//! curved face now runs on past all of that face. It used to stop level with that point, which left a
//! wedge of the face across the exit. A hole that would meet other material on that longer way stops
//! where it did before, and blind holes and holes through a square face are unchanged. Older designs
//! need no rewrite: such a hole is built again when the design is opened. The last release warns about
//! the newer format number, opens the design and ends the hole level with the point again.
