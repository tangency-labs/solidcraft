//! A design material's engineering card (`physical_card`) can be `schema_version` 4, for conditions
//! and values that handbooks of metals print and schema 3 can't hold: a range of diameter,
//! cross-section area or temperature, a casting's class and location, the directions `transverse`
//! and `diagonal`, four more property kinds (reduction of area, Poisson's ratio alone, and clad
//! sheet's secondary modulus in tension and in compression), and a value repeated for another
//! thickness or test method. A card that uses none of these keeps its schema 1, 2 or 3 and is saved
//! exactly as before, so older designs need no rewrite. The last release warns about the newer format
//! number and opens the design, but it can't read a version 4 card: it leaves the design's own
//! materials out, so their bodies show the default material there, and it keeps them, so saving puts
//! them back unless a material was made in that release.
