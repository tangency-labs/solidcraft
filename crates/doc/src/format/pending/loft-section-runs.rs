//! A Surface Loft or a Loft may save `"section_rules": 1`: the pieces of one drawn curve in a
//! section (a spline's spans, an ellipse's quarters) are one curve for the loft, so points pair
//! across the sections by that curve's own parameter and the walls are as smooth as the sections;
//! only corners and the joints between separately drawn curves give edges (#17014). New lofts
//! save it. A design saved before it has no `section_rules`, and its lofts take every stored
//! piece of a section as a curve of their own, as they always did, so their faces, the names of
//! their faces and their shape stay as they were. The last release opens a design that has it
//! with a warning about the newer format number, keeps the field it doesn't read, and builds
//! those lofts the old way.
