//! A Stitch may save `"faced": true`: an open sheet it sews faces the way its first patch faces,
//! however many of the others face the other way, and so does each sheet a pattern or a mirror of
//! it sews copies on to. New Stitches save it. A design saved before it has no `faced`, and its
//! Stitches keep an open sheet facing the way most of its patches do (the first's where as many
//! face each way), as they always did, so a one-sided Thicken, an Offset or a sketch on a face
//! after them keeps its side. The last release opens a design that has it with a warning about the
//! newer format number, keeps the field it doesn't read, and faces those sheets the old way.
