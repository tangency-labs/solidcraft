//! Hole, cylinder and cone reference-edge distances, reference-circle offsets, and hole `at`
//! coordinates written as non-literal expressions (`3/8`, `1 - w`) read bare numbers in the
//! design's length unit, as other feature lengths do (#9015, #34482). Nothing new is saved, and
//! no design is rewritten: designs in millimetres and plain literals such as `0.375` read as
//! before. An older design in other units with such an expression rebuilds once on open; its saved
//! model shows first, the open says which body came out differently, and Undo shows the rebuilt
//! one. The last release warns about the newer format number and reads such non-literal lengths
//! in millimetres.
