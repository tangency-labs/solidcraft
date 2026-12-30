//! A Hole's `clearance` record can hold a wood screw (#25113): `size` is `DIN 7997 4`, `fit` also
//! `pilot`, and `head` `DIN 7997`. They are new values of fields that were there; an older design
//! has none and nothing in it changes, so no step is needed. The last release warns about the
//! newer format, keeps the record and builds the hole at its saved diameter; its Edit Feature
//! opens the hole as one of its own diameter.
