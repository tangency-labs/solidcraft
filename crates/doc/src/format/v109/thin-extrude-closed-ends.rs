//! A Thin Extrude saves which of its ends are closed by a plate as thick as its wall
//! (`thin.close_ends`: `start`, `end` or `both`, #8649). A design without it, and a wall with both
//! ends open, saves nothing and builds as before. The last release warns and keeps the field on
//! save, but builds the wall with both ends open.
