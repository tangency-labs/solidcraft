//! A design material's engineering card (`physical_card`) can be `schema_version` 2: a description,
//! other designations of the same grade, "similar to" designations, and seven more property kinds:
//! elongation at break, proof stress, hardness on a named scale, heat deflection temperature,
//! flexural strength, flexural modulus and tensile modulus. Each property can say its basis
//! (minimum, typical, ...), a direction and a test method, and a kind can repeat when the repeats
//! differ by direction, basis, hardness scale or test load. A card that uses none of these stays
//! `schema_version` 1 and is saved exactly as before, so older designs need no rewrite. The last
//! release warns about the newer format number and opens the design, but it can't read a version 2
//! card: it leaves the design's own materials out, so their bodies show the default material there,
//! and it keeps them, so saving puts them back unless a material was made in that release.
