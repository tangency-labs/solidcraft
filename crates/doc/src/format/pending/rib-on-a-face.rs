//! A Rib can stand on a flat face without a sketch (#36498): `run` holds the face, the starting
//! point, the edge or axis it runs along and its length, and `sketch` and `curves` are left out.
//! Ribs from a sketch are saved as before, and older designs need nothing. The last release can't
//! read a rib without a sketch: it opens the design with a warning, leaves that rib out and keeps
//! it when it saves.
