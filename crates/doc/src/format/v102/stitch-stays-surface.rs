//! A Stitch may save `"stays_surface": true`: a result whose shells close is a closed surface
//! body, not a solid, until a Stitch without it makes it one. Only a Stitch asked for it saves
//! it; a design saved before it has none, and a Stitch there whose result closes makes the solid
//! it always did. The last release opens a design that has it with a warning about the newer
//! format number, keeps the field it doesn't read, and makes that closed result a solid.
