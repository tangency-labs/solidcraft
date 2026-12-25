//! A joint's offset, value or limit, a link's offset, a coupling's size and a move shift written
//! as an expression with a bare number beside a parameter (`1 - w`) read that number in the
//! design's length unit, as a feature's distance and a plane's offset do (#9015, #31221). Nothing
//! new is saved, and no design is rewritten: a design in millimetres, and a plain number such as
//! `0.25`, read as before. An older design in other units with such a length places its parts at
//! the new reading, and the open names each part that moved and says how to keep the old place:
//! the unit written in the length, such as `1 mm - w`. The last release warns about the newer
//! format number and reads such a length's bare number in millimetres.
