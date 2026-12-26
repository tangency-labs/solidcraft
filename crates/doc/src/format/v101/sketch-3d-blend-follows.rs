//! A 3D blend curve can carry `blend`: its own id (`wire`), the two curve ends it was made on
//! (`a`, `a_end`, `b`, `b_end`, each end `start` or `end`) and its continuity with them (`order`,
//! 1 to 4 for G1 to G4), so it is made again from those curves whenever they move or turn (#34066). It is saved
//! only on such a blend; an older design has none, and its blends keep the shape they were made
//! with, as before. The last release opens a design with it with a warning that a newer SolidCraft
//! saved it: its sketch reader does not know the key, so there the blend keeps its shape and does
//! not follow its curves, and saving puts the key back as it came (`crates/doc/src/newer_file.rs`). A record put back on a
//! curve other than the one its `wire` names is not followed. An inner control point moved in the
//! last release, where the blend is an ordinary spline, is made again from the curves the next
//! time this build follows them: the record says the curves own those points.
