//! A stud's or standoff's length written as an expression with a bare number beside a parameter
//! (`1 - w`) reads that number in the design's length unit, as the Hardware command checks it
//! (#9015, #30852). Nothing new is saved, and no design is rewritten: a design in millimetres,
//! and a plain number such as `0.5`, read as before. An older design in other units with such a
//! length records the new reading in its sheet's hardware when it is rebuilt, and the open says
//! that the hardware came out differently. The last release warns about the newer format number
//! and reads such a length's bare number in millimetres.
