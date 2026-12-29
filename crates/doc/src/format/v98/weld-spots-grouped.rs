//! Save a spot weld's spots shown as one grouped symbol: `spots_grouped`, true when its spots,
//! evenly spaced in a row, are labelled d ○ n (e) once (ISO 2553:2019 5.8) instead of one symbol
//! per spot. A stud or plug weld saves it too, for the number and the spacing of its studs or plugs
//! on its one symbol (5.6, 5.11). A weld with one symbol per spot saves no `spots_grouped`, and older designs have
//! none: each spot gets its own symbol. The last release warns about the newer format and
//! preserves the weld data it cannot read when saving.
