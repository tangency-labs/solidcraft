//! A design material's engineering card (`physical_card`) can be `schema_version` 3, for the design
//! values of wrought metal: the grain directions `long_transverse` and `short_transverse`, five
//! more property kinds (compressive yield strength, bearing ultimate and bearing yield strength at
//! an edge distance ratio, compression modulus and shear modulus), the product form and thickness
//! range a value holds for, and up to 64 properties instead of 32. A card that uses none of these
//! keeps its schema 1 or 2 and is saved exactly as before, so older designs need no rewrite. The
//! last release warns about the newer format number and opens the design, but it can't read a
//! version 3 card: it leaves the design's own materials out, so their bodies show the default
//! material there, and it keeps them, so saving puts them back unless a material was made in that
//! release.
