//! A dimension's outermost point of a circle or an arc saves the direction it was picked along
//! (#36404): `extreme_along`, a unit direction in the design, beside `extreme`. It keeps the point
//! on the side of the circle it was picked on when its view is reversed. Written with every
//! outermost point picked from now on. A record without it reads as it did: `extreme` along the
//! dimension's direction as its view has it now. The last release can't read the field, so it
//! warns about the newer format number, sets the record that uses it aside and keeps it through a
//! save, and opens the rest.
