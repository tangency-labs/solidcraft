//! A plane's offset or origin written as an expression with a bare number beside a parameter
//! (`1 - w`) reads that number in the design's length unit, as a box's corner or an extrude's
//! distance does (#9015, #31221). Nothing new is saved, and no design is rewritten: a design in
//! millimetres, and a plain number such as `0.25`, read as before. An older design in other units
//! with such a plane builds it at the new reading; its saved model shows first, and the open says
//! which bodies came out differently, with Undo showing the rebuilt ones. A part mirrored about
//! such a plane goes to the new reading too, and the open names each mirrored occurrence that
//! moved. The last release warns
//! about the newer format number and reads such a plane's bare number in millimetres.
