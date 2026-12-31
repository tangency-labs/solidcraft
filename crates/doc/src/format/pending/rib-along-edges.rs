//! A Rib or Web can follow model edges and 3D sketch curves without a sketch (#36518): `along`
//! holds the picked edges and curves, each with the number that names its walls, and the plane the
//! walls grow in where the curves leave it open. `last_number` is the highest of those numbers once
//! its curve is taken out, so that it is not given again; without it, that is 0. `sketch` and
//! `curves` are then left out. Ribs from a sketch are saved as before, and older designs need
//! nothing. The last release can't read a rib without a sketch: it opens the design with a warning,
//! leaves that rib out and keeps it when it saves.
